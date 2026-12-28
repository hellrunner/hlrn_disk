//! The speed check. It works only with its own temporary file and never with the disk itself.
//! The file is opened as "delete on close", so Windows removes it even if the program crashes.
use crate::model::{Bus, Disk, Verdict};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::Win32::System::Ioctl::FSCTL_SET_COMPRESSION;
use windows::Win32::System::Memory::*;
use windows::core::HSTRING;

const MIB: u64 = 1 << 20;
const FOLDER: &str = "hlrn_disk.tmp";
/// Size of the test file.
pub const FILE: u64 = 512 * MIB;
/// This much has to stay free besides the file.
const RESERVE: u64 = 1024 * MIB;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Test {
    Fill,
    SeqRead,
    ManyRead,
    OneRead,
    SeqWrite,
    ManyWrite,
    OneWrite,
}

/// How a test talks to the file.
#[derive(Clone, Copy)]
struct Job {
    write: bool,
    random: bool,
    block: usize,
    /// Requests in flight.
    depth: usize,
    /// Not counted: the disk wakes up and gets up to speed.
    warm: Duration,
    time: Duration,
    /// Stop after this many bytes, to spare the disk.
    limit: u64,
}

impl Test {
    /// The order: writing goes last, so its caches do not spoil the reading.
    pub const ALL: [Test; 7] = [Test::Fill, Test::SeqRead, Test::ManyRead, Test::OneRead, Test::SeqWrite, Test::ManyWrite, Test::OneWrite];

    pub fn name(self) -> &'static str {
        match self {
            Test::Fill => "Готовлю файл",
            Test::SeqRead => "Чтение больших файлов",
            Test::ManyRead => "Чтение: много мелких запросов",
            Test::OneRead => "Чтение: мелкие запросы по одному",
            Test::SeqWrite => "Запись больших файлов",
            Test::ManyWrite => "Запись: много мелких запросов",
            Test::OneWrite => "Запись: мелкие запросы по одному",
        }
    }

    /// The same shapes as in CrystalDiskMark: 1 MiB with 8 requests, 4 KiB with 32 requests and with one.
    fn job(self) -> Job {
        let (warm, time) = (Duration::from_millis(300), Duration::from_millis(2500));
        let read = Job { write: false, random: false, block: MIB as usize, depth: 8, warm, time, limit: u64::MAX };
        let write = Job { write: true, warm: Duration::ZERO, ..read };
        let small = |j: Job, depth| Job { random: true, block: 4096, depth, ..j };
        match self {
            Test::Fill => Job { time: Duration::from_secs(15), limit: FILE, ..write },
            Test::SeqRead => read,
            Test::ManyRead => small(read, 32),
            Test::OneRead => small(read, 1),
            Test::SeqWrite => Job { limit: 1024 * MIB, ..write },
            Test::ManyWrite => Job { limit: 256 * MIB, ..small(write, 32) },
            Test::OneWrite => Job { limit: 64 * MIB, ..small(write, 1) },
        }
    }
}

/// The most one check can write, bytes.
pub fn most_written() -> u64 {
    Test::ALL.iter().map(|t| t.job()).filter(|j| j.write).map(|j| j.limit).sum()
}

/// Megabytes (millions of bytes) per second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Speeds {
    pub seq_read: f64,
    pub seq_write: f64,
    pub many_read: f64,
    pub many_write: f64,
    pub one_read: f64,
    pub one_write: f64,
}

impl Speeds {
    fn put(&mut self, t: Test, v: f64) {
        match t {
            Test::Fill => {}
            Test::SeqRead => self.seq_read = v,
            Test::ManyRead => self.many_read = v,
            Test::OneRead => self.one_read = v,
            Test::SeqWrite => self.seq_write = v,
            Test::ManyWrite => self.many_write = v,
            Test::OneWrite => self.one_write = v,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    Cancelled,
    Failed(String),
}

fn failed(what: &str, e: impl std::fmt::Display) -> Stop {
    Stop::Failed(format!("{what}: {e}"))
}

/// Bytes the user may still write there.
pub fn free(root: &Path) -> Option<u64> {
    let mut n = 0;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(root), Some(&mut n), None, None).ok()? };
    Some(n)
}

pub fn enough(free: u64) -> bool {
    free >= FILE + RESERVE
}

/// A real folder, not a link that leads somewhere else.
fn is_plain_folder(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
}

fn is_ours(name: &str) -> bool {
    name.strip_prefix("speed-").and_then(|n| n.strip_suffix(".tmp")).is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// Removes what a power cut could leave behind. Touches only files with our names;
/// a file in use by another copy of the program is locked and stays.
pub fn clean(root: &Path) {
    let dir = root.join(FOLDER);
    if !is_plain_folder(&dir) {
        return;
    }
    for f in fs::read_dir(&dir).into_iter().flatten().flatten() {
        if f.file_type().is_ok_and(|t| t.is_file()) && f.file_name().to_str().is_some_and(is_ours) {
            let _ = fs::remove_file(f.path());
        }
    }
    // Works only for an empty folder.
    let _ = fs::remove_dir(dir);
}

/// Page-aligned memory: unbuffered access demands it.
struct Memory {
    at: *mut u8,
    len: usize,
}

impl Memory {
    fn new(len: usize) -> Result<Self, Stop> {
        let at = unsafe { VirtualAlloc(None, len, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) }.cast::<u8>();
        if at.is_null() {
            return Err(Stop::Failed("Не хватило памяти".into()));
        }
        // Random data: some disks compress what they write and would look faster than they are.
        let words = unsafe { std::slice::from_raw_parts_mut(at.cast::<u64>(), len / 8) };
        let mut r = Random(0x9E37_79B9_7F4A_7C15);
        words.iter_mut().for_each(|w| *w = r.next());
        Ok(Self { at, len })
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        unsafe {
            let _ = VirtualFree(self.at.cast(), 0, MEM_RELEASE);
        }
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

struct TestFile {
    file: HANDLE,
    port: HANDLE,
    dir: PathBuf,
    size: u64,
}

impl TestFile {
    fn create(root: &Path) -> Result<Self, Stop> {
        let dir = root.join(FOLDER);
        if let Err(e) = fs::create_dir(&dir)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(failed("Не удалось создать временную папку", e));
        }
        if !is_plain_folder(&dir) {
            return Err(Stop::Failed(format!("{} - не обычная папка", dir.display())));
        }
        let path = dir.join(format!("speed-{}.tmp", std::process::id()));
        let flags = FILE_FLAG_NO_BUFFERING | FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE | FILE_ATTRIBUTE_TEMPORARY;
        unsafe {
            // CREATE_NEW: never over an existing file. No sharing: nobody else can touch it.
            let file = CreateFileW(&HSTRING::from(path.as_path()), GENERIC_READ.0 | GENERIC_WRITE.0 | DELETE.0, FILE_SHARE_NONE, None, CREATE_NEW, flags, None);
            let file = file.map_err(|e| {
                let _ = fs::remove_dir(&dir);
                failed("Не удалось создать временный файл", e.message())
            })?;
            let mut t = Self { file, port: HANDLE::default(), dir, size: FILE };
            // The folder may be compressed; this file must not be. Other file systems just refuse.
            let mut got = 0;
            let _ = DeviceIoControl(file, FSCTL_SET_COMPRESSION, Some([0u8; 2].as_ptr().cast()), 2, None, 0, Some(&mut got), None);
            t.port = CreateIoCompletionPort(file, None, 0, 1).map_err(|e| failed("Ошибка Windows", e.message()))?;
            t.resize(FILE)?;
            Ok(t)
        }
    }

    fn resize(&mut self, size: u64) -> Result<(), Stop> {
        let end = size as i64;
        unsafe { SetFileInformationByHandle(self.file, FileEndOfFileInfo, (&raw const end).cast::<c_void>(), 8) }.map_err(|e| failed("Не удалось занять место", e.message()))?;
        self.size = size;
        Ok(())
    }

    /// Returns bytes and seconds. `tick` gets the share done, 0..=1.
    fn go(&self, job: Job, memory: &mut Option<Memory>, cancel: &AtomicBool, tick: &mut dyn FnMut(f32)) -> Result<(u64, f64), Stop> {
        let (at, room) = memory.as_ref().map(|m| (m.at, m.len)).ok_or(Stop::Cancelled)?;
        assert!(job.block * job.depth <= room);
        let blocks = self.size / job.block as u64;
        let mut calls = vec![OVERLAPPED::default(); job.depth];
        // Windows keeps these addresses while requests are in flight; the list is never moved.
        let base = calls.as_mut_ptr();
        let mut done = vec![OVERLAPPED_ENTRY::default(); job.depth];
        let mut random = Random(0xD1B5_4A32_D192_ED03);
        let (mut asked, mut turn, mut flying) = (0u64, 0u64, 0usize);
        let mut error: Option<Stop> = None;
        let start = Instant::now();
        let from = start + job.warm;
        let end = from + job.time;
        let (mut bytes, mut last) = (0u64, start);
        let mut idle: Vec<usize> = (0..job.depth).collect();
        let mut told = start;
        let mut stuck = start;
        loop {
            let now = Instant::now();
            if cancel.load(Relaxed) && error.is_none() {
                error = Some(Stop::Cancelled);
                unsafe {
                    let _ = CancelIoEx(self.file, None);
                }
            }
            while error.is_none() && now < end && asked < job.limit {
                let Some(i) = idle.pop() else { break };
                let block = if job.random { random.next() % blocks } else { turn % blocks };
                turn += 1;
                let offset = block * job.block as u64;
                let result = unsafe {
                    let call = base.add(i);
                    *call = OVERLAPPED::default();
                    (*call).Anonymous.Anonymous.Offset = offset as u32;
                    (*call).Anonymous.Anonymous.OffsetHigh = (offset >> 32) as u32;
                    let data = std::slice::from_raw_parts_mut(at.add(i * job.block), job.block);
                    if job.write { WriteFile(self.file, Some(data), None, Some(call)) } else { ReadFile(self.file, Some(data), None, Some(call)) }
                };
                match result {
                    Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => {
                        error = Some(failed(if job.write { "Ошибка записи" } else { "Ошибка чтения" }, e.message()));
                        idle.push(i);
                    }
                    _ => {
                        asked += job.block as u64;
                        flying += 1;
                    }
                }
            }
            if flying == 0 {
                break;
            }
            let mut n = 0;
            let waited = unsafe { GetQueuedCompletionStatusEx(self.port, &mut done, &mut n, 100, false) };
            let now = Instant::now();
            if waited.is_err() {
                // Nothing for half a minute: the disk hangs. Windows may still write to this memory, so it is left alone for good.
                if now - stuck > Duration::from_secs(30) {
                    std::mem::forget(memory.take());
                    std::mem::forget(calls);
                    return Err(error.unwrap_or(Stop::Failed("Диск не отвечает".into())));
                }
                continue;
            }
            stuck = now;
            for d in &done[..n as usize] {
                idle.push(unsafe { d.lpOverlapped.offset_from(base) } as usize);
                flying -= 1;
                if (d.Internal != 0 || d.dwNumberOfBytesTransferred as usize != job.block) && error.is_none() {
                    error = Some(Stop::Failed(format!("Диск не смог {} данные (код {:#x})", if job.write { "записать" } else { "прочитать" }, d.Internal)));
                }
                if now >= from {
                    bytes += job.block as u64;
                    last = now;
                }
            }
            if now - told > Duration::from_millis(80) {
                told = now;
                let time = (now - start).as_secs_f32() / (job.warm + job.time).as_secs_f32();
                tick(time.max(asked as f32 / job.limit as f32).min(1.0));
            }
        }
        match error {
            Some(e) => Err(e),
            None => Ok((bytes, (last - from).as_secs_f64().max(1e-6))),
        }
    }
}

impl Drop for TestFile {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.file);
            if !self.port.is_invalid() {
                let _ = CloseHandle(self.port);
            }
        }
        let _ = fs::remove_dir(&self.dir);
    }
}

/// `root` is the top folder of a volume. `tell` gets the running test and its share done.
pub fn run(root: &Path, cancel: &AtomicBool, mut tell: impl FnMut(Test, f32, &Speeds)) -> Result<Speeds, Stop> {
    clean(root);
    if !enough(free(root).ok_or(Stop::Failed("Диск недоступен".into()))?) {
        return Err(Stop::Failed("Мало места: нужно 1,6 ГБ свободных".into()));
    }
    // Declared before the file: on the way out the file is closed first, the memory goes after it.
    let mut memory = Some(Memory::new(8 * MIB as usize)?);
    let mut file = TestFile::create(root)?;
    let mut speeds = Speeds::default();
    for t in Test::ALL {
        tell(t, 0.0, &speeds);
        let (bytes, seconds) = file.go(t.job(), &mut memory, cancel, &mut |x| tell(t, x, &speeds))?;
        if t == Test::Fill {
            if bytes < 32 * MIB {
                return Err(Stop::Failed("Диск слишком медленный для этой проверки".into()));
            }
            // A slow stick gets a smaller file instead of a long wait.
            if bytes < FILE {
                file.resize(bytes)?;
            }
        }
        speeds.put(t, bytes as f64 / 1e6 / seconds);
    }
    Ok(speeds)
}

/// The result in plain words.
pub fn explain(d: &Disk, s: &Speeds) -> Vec<String> {
    let mut out = vec![];
    let ssd = d.hdd == Some(false);
    let share = d.link.map(|l| (l, s.seq_read / l.ceiling() * 100.0));
    out.push(match (d.bus, share) {
        _ if d.hdd == Some(true) => if s.seq_read >= 80.0 { "Нормальная скорость для жёсткого диска." } else { "Медленно для жёсткого диска. Возможно, он сейчас занят." }.into(),
        (_, Some((l, p))) if p >= 80.0 && !l.full() => format!("Диск упёрся в подключение: чтение почти на пределе {}, а сам он умеет {}.", l.text(), l.best()),
        (_, Some((l, p))) if p >= 80.0 => format!("Раскрыт полностью: чтение почти упирается в предел {}.", l.text()),
        (Bus::Nvme, Some((l, p))) if p >= 40.0 => format!("Подключение не мешает: занято {p:.0}% от предела {}. Сравни чтение со скоростью на коробке диска.", l.text()),
        (_, Some((l, p))) => format!("Занято только {p:.0}% от предела {}. Диск может быть занят, нагрет, заполнен или просто такой по паспорту.", l.text()),
        _ => format!("Большие файлы читаются со скоростью {:.0} МБ/с.", s.seq_read),
    });
    out.push(
        match s.one_read {
            x if x >= 40.0 => "Мелкие файлы очень быстро: Windows, программы и игры не ждут диск.",
            x if x >= 15.0 => "Мелкие файлы быстро: подходит для Windows, программ и игр.",
            x if x >= 5.0 => "Мелкие файлы средне: для Windows лучше диск побыстрее.",
            _ => "Мелкие файлы медленно: подходит для хранения, а Windows и игры лучше держать на SSD.",
        }
        .into(),
    );
    if ssd && s.seq_write < s.seq_read * 0.3 {
        out.push("Запись намного медленнее чтения. Так бывает, когда на диске мало места или он только что много писал.".into());
    }
    out
}

/// Shown before the check starts.
pub fn warnings(d: &Disk) -> Vec<String> {
    let gb = most_written() as f64 / 1e9;
    let mut out = vec![format!("Программа запишет до {gb:.0} ГБ во временный файл и сразу его удалит. Твои файлы она не трогает.")];
    if d.hdd != Some(true) {
        out.push("Запись немного расходует ресурс SSD, поэтому не запускай проверку без нужды.".into());
    }
    if matches!(d.verdict().0, Verdict::Watch | Verdict::Bad) {
        out.push("Диск не в порядке. Сначала скопируй с него важные данные: нагрузка может его добить.".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Health, Link, tests::disk};

    fn root(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("hlrn-disk-{name}-{}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn writes_no_more_than_promised() {
        assert!(most_written() <= 2_000_000_000, "{}", most_written());
        assert!(enough(FILE + RESERVE) && !enough(FILE + RESERVE - 1));
    }

    #[test]
    fn cleans_only_its_own() {
        let root = root("clean");
        let dir = root.join(FOLDER);
        fs::create_dir(&dir).unwrap();
        for f in ["speed-12.tmp", "speed-.tmp", "speed-1x.tmp", "photo.jpg"] {
            fs::write(dir.join(f), "x").unwrap();
        }
        fs::write(root.join("speed-12.tmp"), "x").unwrap();
        clean(&root);
        let mut left: Vec<_> = fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["photo.jpg", "speed-.tmp", "speed-1x.tmp"]);
        assert!(root.join("speed-12.tmp").exists());
        fs::remove_dir_all(&dir).unwrap();
        fs::create_dir(&dir).unwrap();
        clean(&root);
        assert!(!dir.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_locked_file_stays() {
        let root = root("lock");
        let mut t = TestFile::create(&root).unwrap();
        t.resize(MIB).unwrap();
        clean(&root);
        assert_eq!(fs::read_dir(root.join(FOLDER)).unwrap().count(), 1);
        // A second file with the same name is refused and leaves the first one alone.
        assert!(matches!(TestFile::create(&root), Err(Stop::Failed(_))));
        assert_eq!(fs::read_dir(root.join(FOLDER)).unwrap().count(), 1);
        drop(t);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn small_job_runs_and_leaves_nothing() {
        let root = root("job");
        let mut memory = Some(Memory::new(8 * MIB as usize).unwrap());
        let mut t = TestFile::create(&root).unwrap();
        t.resize(8 * MIB).unwrap();
        let no = AtomicBool::new(false);
        let fill = Job { limit: 8 * MIB, ..Test::Fill.job() };
        assert_eq!(t.go(fill, &mut memory, &no, &mut |_| {}).unwrap().0, 8 * MIB);
        let read = Job { warm: Duration::ZERO, time: Duration::from_millis(100), ..Test::ManyRead.job() };
        assert!(t.go(read, &mut memory, &no, &mut |_| {}).unwrap().0 > 0);
        // Cancelling stops at once.
        let begin = Instant::now();
        assert_eq!(t.go(Test::SeqRead.job(), &mut memory, &AtomicBool::new(true), &mut |_| {}), Err(Stop::Cancelled));
        assert!(begin.elapsed() < Duration::from_secs(1));
        // A failed request is reported: reading past the end.
        t.size = 64 * MIB;
        let past = Job { limit: 64 * MIB, warm: Duration::ZERO, ..Test::SeqRead.job() };
        assert!(matches!(t.go(past, &mut memory, &no, &mut |_| {}), Err(Stop::Failed(_))));
        drop(t);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn plain_words() {
        let mut d = disk(Some(Health::default()));
        d.link = Some(Link::Pcie { now: (3, 4), max: (3, 4) });
        let s = Speeds { seq_read: 3500.0, seq_write: 900.0, one_read: 50.0, ..Default::default() };
        let t = explain(&d, &s);
        assert!(t[0].starts_with("Раскрыт полностью") && t.len() == 3, "{t:?}");
        assert!(explain(&d, &Speeds { seq_read: 2500.0, ..s })[0].contains("63%"));
        assert!(explain(&d, &Speeds { seq_read: 500.0, ..s })[0].starts_with("Занято только 13%"));
        d.link = Some(Link::Pcie { now: (3, 4), max: (4, 4) });
        assert!(explain(&d, &s)[0].starts_with("Диск упёрся в подключение"));
        d.hdd = Some(true);
        assert!(explain(&d, &Speeds { seq_read: 130.0, one_read: 0.6, ..s })[1].contains("медленно"));
        assert_eq!(warnings(&d).len(), 1);
        d.health = Some(Health { replaced: Some(3), ..Default::default() });
        assert_eq!(warnings(&d).len(), 2);
    }
}
