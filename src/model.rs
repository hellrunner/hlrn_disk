//! What is known about a disk, how raw answers are read, and the verdict. No Windows calls here.
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Bus {
    Nvme,
    Sata,
    Usb,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Link {
    /// Generation and lanes: now, and the most the disk can do.
    Pcie { now: (u8, u8), max: (u8, u8) },
    /// Generation 1..=3.
    Sata { now: u8, max: u8 },
}

impl Link {
    pub fn full(self) -> bool {
        match self {
            Link::Pcie { now, max } => now.0 >= max.0 && now.1 >= max.1,
            Link::Sata { now, max } => now >= max,
        }
    }

    /// The most the bus can carry, MB/s, after the line coding.
    pub fn ceiling(self) -> f64 {
        match self {
            Link::Pcie { now: (version, lanes), .. } => {
                let lane = match version {
                    0 | 1 => 250.0,
                    2 => 500.0,
                    n => 984.6 * f64::from(1u32 << (n - 3).min(4)),
                };
                lane * f64::from(lanes)
            }
            Link::Sata { now, .. } => 150.0 * f64::from(1u32 << (now.max(1) - 1).min(2)),
        }
    }

    pub fn text(self) -> String {
        match self {
            Link::Pcie { now, .. } => format!("PCIe {}.0 x{}", now.0, now.1),
            Link::Sata { now, .. } => format!("SATA {}", sata_speed(now)),
        }
    }

    pub fn best(self) -> String {
        match self {
            Link::Pcie { max, .. } => format!("PCIe {}.0 x{}", max.0, max.1),
            Link::Sata { max, .. } => format!("SATA {}", sata_speed(max)),
        }
    }
}

fn sata_speed(generation: u8) -> &'static str {
    match generation {
        1 => "1,5 Гбит/с",
        2 => "3 Гбит/с",
        _ => "6 Гбит/с",
    }
}

/// One line of the detailed table.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Attr {
    /// 0: not a SATA attribute.
    pub id: u8,
    pub name: String,
    /// The disk's own score, now and the worst ever. SATA only.
    pub score: Option<(u8, u8)>,
    pub raw: String,
}

/// None everywhere means "the disk does not tell".
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Health {
    pub temp: Option<i32>,
    /// Too hot from here on.
    pub hot: Option<i32>,
    /// Percent of the rated life, may go over 100.
    pub used: Option<u8>,
    pub hours: Option<u64>,
    pub starts: Option<u64>,
    pub written: Option<u64>,
    pub read: Option<u64>,
    /// Data the disk could not give back.
    pub errors: Option<u64>,
    /// Bad sectors replaced by spare ones.
    pub replaced: Option<u64>,
    /// Sectors waiting to be checked again, and the hopeless ones.
    pub pending: Option<u64>,
    pub lost: Option<u64>,
    /// Broken transfers on the SATA cable.
    pub cable: Option<u64>,
    pub power_cuts: Option<u64>,
    /// Spare blocks left and the lowest allowed, percent.
    pub spare: Option<(u8, u8)>,
    /// The disk itself says that it is failing.
    pub failing: Option<bool>,
    /// NVMe "critical warning" bits.
    pub critical: u8,
    pub attrs: Vec<Attr>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Disk {
    pub number: u32,
    pub name: String,
    pub bus: Bus,
    pub size: u64,
    /// Spinning plates.
    pub hdd: Option<bool>,
    pub letters: Vec<char>,
    pub link: Option<Link>,
    pub health: Option<Health>,
    /// Tells this disk from others in the history; the serial number can not be read back from it.
    #[serde(skip)]
    pub key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Verdict {
    Good,
    Unknown,
    Watch,
    Bad,
}

impl Verdict {
    pub fn text(self) -> &'static str {
        match self {
            Verdict::Good => "Хорошо",
            Verdict::Watch => "Следи",
            Verdict::Bad => "Срочно копируй данные",
            Verdict::Unknown => "Неизвестно",
        }
    }
}

impl Disk {
    pub fn kind(&self) -> &'static str {
        match (self.bus, self.hdd) {
            (Bus::Nvme, _) => "NVMe SSD",
            (Bus::Sata, Some(false)) => "SATA SSD",
            (Bus::Sata, Some(true)) => "жёсткий диск",
            (Bus::Usb, Some(true)) => "жёсткий диск USB",
            (Bus::Usb, _) => "USB",
            (_, Some(true)) => "жёсткий диск",
            _ => "диск",
        }
    }

    /// The verdict and why, the worst reasons first.
    pub fn verdict(&self) -> (Verdict, Vec<String>) {
        let Some(h) = &self.health else {
            let why = if self.bus == Bus::Usb { "Диск не отдал данные о здоровье. У USB-дисков так бывает часто." } else { "Диск не отдал данные о здоровье." };
            return (Verdict::Unknown, vec![why.into()]);
        };
        let (mut bad, mut watch) = (vec![], vec![]);
        if h.failing == Some(true) {
            bad.push("Диск сам предупреждает о скорой поломке.".to_string());
        }
        if h.critical & 0x04 != 0 {
            bad.push("Диск сообщает, что стал ненадёжным.".into());
        }
        if h.critical & 0x08 != 0 {
            bad.push("Диск перешёл в режим \"только чтение\".".into());
        }
        if h.critical & 0x10 != 0 {
            bad.push("Не работает защита от отключения питания.".into());
        }
        if h.critical & 0x01 != 0 || h.spare.is_some_and(|(left, min)| left < min) {
            bad.push("Кончились запасные блоки.".into());
        }
        if let Some(n) = h.lost.filter(|n| *n > 0) {
            watch.push(format!("Нечитаемые секторы: {}.", number(n)));
        }
        if let Some(n) = h.pending.filter(|n| *n > 0) {
            watch.push(format!("Подозрительные секторы: {}.", number(n)));
        }
        if let Some(n) = h.errors.filter(|n| *n > 0) {
            watch.push(format!("Ошибки данных: {}.", number(n)));
        }
        if let Some(n) = h.replaced.filter(|n| *n > 0) {
            watch.push(format!("Плохие секторы заменены запасными: {}. Если число растёт, меняй диск.", number(n)));
        }
        match h.used {
            Some(100..) => watch.push("Ресурс по паспорту исчерпан.".into()),
            Some(n @ 90..) => watch.push(format!("Ресурс почти исчерпан: {n}%.")),
            _ => {}
        }
        if h.critical & 0x02 != 0 || h.temp.zip(h.hot).is_some_and(|(t, hot)| t >= hot) {
            watch.push("Перегрев. Проверь обдув.".into());
        }
        if h.critical & !0x1F != 0 {
            watch.push("Диск сообщает о неполадке, подробности в таблице ниже.".into());
        }
        let verdict = if !bad.is_empty() {
            Verdict::Bad
        } else if !watch.is_empty() {
            Verdict::Watch
        } else if h.failing.is_none() && h.spare.is_none() && h.replaced.is_none() {
            return (Verdict::Unknown, vec!["Диск сообщает слишком мало, чтобы судить о нём.".into()]);
        } else {
            Verdict::Good
        };
        bad.extend(watch);
        if bad.is_empty() {
            bad.push("Диск не сообщает о проблемах.".into());
        }
        (verdict, bad)
    }

    /// Worth knowing, but not a reason to worry about the disk.
    pub fn note(&self) -> Option<String> {
        if let Some(l @ Link::Pcie { .. }) = self.link.filter(|l| !l.full()) {
            return Some(format!("Диск умеет {}, а подключён как {}. Столько дают слот, плата или процессор.", l.best(), l.text()));
        }
        if let Some(l) = self.link.filter(|l| !l.full()) {
            return Some(format!("Диск умеет {}, а подключён как {}. Проверь кабель и порт.", l.best(), l.text()));
        }
        let n = self.health.as_ref()?.cable.filter(|n| *n > 0)?;
        Some(format!("Были сбои связи по кабелю SATA: {}. Если число растёт, проверь кабель.", number(n)))
    }
}

// ---------- Raw answers ----------

fn le(b: &[u8], at: usize, len: usize) -> u64 {
    b.get(at..at + len).map_or(0, |b| b.iter().rev().fold(0, |n, x| n << 8 | u64::from(*x)))
}

/// The NVMe health page (log 02h), 512 bytes.
pub fn nvme(b: &[u8]) -> Option<Health> {
    // A live disk always has a temperature; all zeroes mean an empty answer.
    let kelvin = le(b, 1, 2) as i32;
    if b.len() < 192 || kelvin == 0 {
        return None;
    }
    // The counters are 16 bytes long, 8 are more than enough.
    let n = |at| le(b, at, 8);
    // One unit is a thousand of 512-byte sectors.
    let bytes = |at| n(at).saturating_mul(512_000);
    let mut attrs = vec![];
    let mut row = |name: &str, raw: String| attrs.push(Attr { id: 0, name: name.into(), score: None, raw });
    row("Критические предупреждения", format!("{:#04x}", b[0]));
    row("Температура", format!("{} °C", kelvin - 273));
    row("Запасные блоки", format!("{}%", b[3]));
    row("Наименьший запас", format!("{}%", b[4]));
    row("Израсходовано ресурса", format!("{}%", b[5]));
    row("Прочитано", size(bytes(32)));
    row("Записано", size(bytes(48)));
    row("Команд чтения", number(n(64)));
    row("Команд записи", number(n(80)));
    row("Занят работой, минут", number(n(96)));
    row("Включений", number(n(112)));
    row("Часов работы", number(n(128)));
    row("Внезапных отключений питания", number(n(144)));
    row("Ошибок данных", number(n(160)));
    row("Записей в журнале ошибок", number(n(176)));
    Some(Health {
        temp: Some(kelvin - 273),
        used: Some(b[5]),
        hours: Some(n(128)),
        starts: Some(n(112)),
        read: Some(bytes(32)),
        written: Some(bytes(48)),
        errors: Some(n(160)),
        power_cuts: Some(n(144)),
        spare: Some((b[3], b[4])),
        critical: b[0],
        attrs,
        ..Default::default()
    })
}

/// The SATA attribute table: 512 bytes, 30 records of 12 bytes from the third byte on.
pub fn smart(b: &[u8], model: &str, hdd: bool) -> Option<Health> {
    let mut h = Health { hot: Some(if hdd { 55 } else { 70 }), ..Default::default() };
    let model = model.to_uppercase();
    let is = |names: &[&str]| names.iter().any(|n| model.starts_with(n));
    let (samsung, seagate) = (is(&["SAMSUNG"]), is(&["ST"]) && hdd);
    let (crucial, intel) = (is(&["CRUCIAL", "MICRON", "CT"]) && !hdd, is(&["INTEL"]));
    let (kingston, plextor) = (is(&["KINGSTON"]), is(&["PLEXTOR"]));
    let mut airflow = None;
    for r in b.get(2..362)?.chunks_exact(12).filter(|r| r[0] != 0) {
        let (id, score, raw) = (r[0], r[3], le(r, 5, 6));
        // Some makers keep other things in the upper bytes.
        let low = raw & 0xFFFF_FFFF;
        h.attrs.push(Attr { id, name: attr_name(id, hdd).into(), score: Some((score, r[4])), raw: number(raw) });
        let degrees = Some((raw & 0xFF) as i32).filter(|t| (1..=100).contains(t));
        match id {
            0x05 => h.replaced = Some(low),
            0x09 => h.hours = Some(low),
            0x0C => h.starts = Some(low),
            0xBE => airflow = degrees,
            0xC2 => h.temp = degrees,
            // SSD makers use these two in their own ways.
            0xC5 if hdd => h.pending = Some(low),
            0xC6 if hdd => h.lost = Some(low),
            0xBB => h.errors = Some(low),
            0xC7 => h.cable = Some(low),
            // The units and the life score are known only for these makers.
            0xF1 if seagate || samsung => h.written = Some(raw.saturating_mul(512)),
            0xF2 if seagate || samsung => h.read = Some(raw.saturating_mul(512)),
            0xF1 if plextor || intel => h.written = Some(raw << 25),
            0xF2 if plextor || intel => h.read = Some(raw << 25),
            0xF1 if kingston => h.written = Some(raw << 30),
            0xF2 if kingston => h.read = Some(raw << 30),
            0xF6 if crucial => h.written = Some(raw.saturating_mul(512)),
            0xB1 if samsung => h.used = Some(100u8.saturating_sub(score)),
            0xCA if crucial => h.used = Some(100u8.saturating_sub(score)),
            0xE9 if intel => h.used = Some(100u8.saturating_sub(score)),
            0xE7 if kingston => h.used = Some(100u8.saturating_sub(score)),
            _ => {}
        }
    }
    h.temp = h.temp.or(airflow);
    (!h.attrs.is_empty()).then_some(h)
}

/// Standard SATA statistics (log 04h). They mean the same for every maker, so they win over attributes.
pub fn statistics(h: &mut Health, page: u8, b: &[u8]) {
    if b.len() < 512 || b[2] != page {
        return;
    }
    // The upper byte of each record tells whether it is filled in.
    let get = |at: usize, len: usize| (b[at + 7] & 0xC0 == 0xC0).then(|| le(b, at, len));
    match page {
        1 => {
            h.hours = get(16, 4).or(h.hours);
            h.written = get(24, 6).map(|n| n.saturating_mul(512)).or(h.written);
            h.read = get(40, 6).map(|n| n.saturating_mul(512)).or(h.read);
        }
        // Reads that failed for good. The attribute may stay at zero while this one grows.
        4 => h.errors = get(8, 4).max(h.errors),
        5 => h.temp = get(8, 1).map(|t| i32::from(t as u8 as i8)).or(h.temp),
        7 => h.used = get(8, 1).map(|n| n as u8).or(h.used),
        _ => {}
    }
}

/// What the SATA "identify" page tells of the link.
pub fn sata_link(b: &[u8]) -> Option<Link> {
    let (can, now) = (le(b, 152, 2), le(b, 154, 2));
    let max = (1..=3).rev().find(|g| can != 0xFFFF && can >> g & 1 == 1)?;
    let now = (now >> 1 & 7) as u8;
    (1..=3).contains(&now).then_some(Link::Sata { now, max })
}

fn attr_name(id: u8, hdd: bool) -> &'static str {
    match id {
        0x01 => "Ошибки чтения",
        0x03 => "Время раскрутки",
        0x04 => "Запуски и остановки",
        0x05 => "Заменённые секторы",
        0x07 => "Ошибки поиска дорожки",
        0x09 => "Часы работы",
        0x0A => "Повторы раскрутки",
        0x0C => "Включения",
        0xAB | 0xB5 => "Сбои записи",
        0xAC | 0xB6 => "Сбои стирания",
        0xAD if !hdd => "Среднее число стираний",
        0xAE => "Внезапные отключения питания",
        0xB1 if !hdd => "Износ ячеек",
        0xB7 => "Снижения скорости SATA",
        0xB8 => "Ошибки внутри диска",
        0xBB => "Невосстановимые ошибки",
        0xBC => "Команды без ответа",
        0xBD if hdd => "Запись на неверной высоте",
        0xBE => "Температура корпуса",
        0xBF if hdd => "Удары",
        0xC0 => "Аварийные отключения",
        0xC1 if hdd => "Парковки головок",
        0xC2 => "Температура",
        0xC4 => "Попытки замены секторов",
        0xC5 => "Подозрительные секторы",
        0xC6 => "Нечитаемые секторы",
        0xC7 => "Сбои связи по кабелю",
        0xCA if !hdd => "Остаток ресурса",
        0xE7 if !hdd => "Остаток ресурса",
        0xE8 if !hdd => "Запасные блоки",
        0xE9 if !hdd => "Износ памяти",
        0xF0 if hdd => "Часы полёта головок",
        0xF1 => "Всего записано",
        0xF2 => "Всего прочитано",
        0xFE if hdd => "Защита от падения",
        _ => "Особое значение производителя",
    }
}

// ---------- Text ----------

/// 1234567 -> 1 234 567
pub fn number(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    out
}

fn short(x: f64) -> String {
    let s = if x < 9.95 { format!("{x:.1}") } else { format!("{x:.0}") };
    s.replace('.', ",").trim_end_matches(",0").to_string()
}

/// Decimal units, as on the box of a disk.
pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    match b {
        _ if b >= 999.5e9 => format!("{} ТБ", short(b / 1e12)),
        _ if b >= 1e9 => format!("{} ГБ", short(b / 1e9)),
        _ => format!("{} МБ", short(b / 1e6)),
    }
}

pub fn hours(h: u64) -> String {
    match h {
        0..=47 => format!("{h} ч"),
        48..=8759 => format!("{} дн", h / 24),
        _ => {
            let years = short(h as f64 / 8760.0);
            let word = match years.parse::<u64>() {
                Err(_) => "года",
                Ok(n) if n % 10 == 1 && n % 100 != 11 => "год",
                Ok(n) if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => "года",
                _ => "лет",
            };
            format!("{years} {word}")
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn put(b: &mut [u8], at: usize, n: u64) {
        b[at..at + 8].copy_from_slice(&n.to_le_bytes());
    }

    fn nvme_page() -> Vec<u8> {
        let mut b = vec![0; 512];
        b[1..3].copy_from_slice(&310u16.to_le_bytes());
        (b[3], b[4], b[5]) = (100, 10, 4);
        put(&mut b, 48, 1000);
        put(&mut b, 128, 9000);
        b
    }

    fn table(rows: &[(u8, u8, u64)]) -> Vec<u8> {
        let mut b = vec![0; 512];
        for (i, (id, score, raw)) in rows.iter().enumerate() {
            let at = 2 + i * 12;
            (b[at], b[at + 3], b[at + 4]) = (*id, *score, *score);
            b[at + 5..at + 11].copy_from_slice(&raw.to_le_bytes()[..6]);
        }
        b
    }

    pub fn disk(health: Option<Health>) -> Disk {
        Disk { number: 0, name: "X".into(), bus: Bus::Nvme, size: 0, hdd: Some(false), letters: vec![], link: None, health, key: String::new() }
    }

    #[test]
    fn nvme_is_read() {
        let h = nvme(&nvme_page()).unwrap();
        assert_eq!((h.temp, h.used, h.hours, h.written, h.spare), (Some(37), Some(4), Some(9000), Some(512_000_000), Some((100, 10))));
        assert_eq!(disk(Some(h)).verdict().0, Verdict::Good);
        assert!(nvme(&[0; 512]).is_none() && nvme(&[1; 20]).is_none());
    }

    #[test]
    fn nvme_verdicts() {
        let check = |at: usize, value: u8| {
            let mut b = nvme_page();
            b[at] = value;
            disk(nvme(&b)).verdict().0
        };
        for bit in [0x01, 0x04, 0x08, 0x10] {
            assert_eq!(check(0, bit), Verdict::Bad);
        }
        assert_eq!((check(0, 0x02), check(0, 0x20)), (Verdict::Watch, Verdict::Watch));
        assert_eq!((check(3, 9), check(3, 10)), (Verdict::Bad, Verdict::Good));
        assert_eq!((check(5, 89), check(5, 90), check(5, 130)), (Verdict::Good, Verdict::Watch, Verdict::Watch));
        assert_eq!(check(160, 1), Verdict::Watch);
        let mut hot = nvme(&nvme_page()).unwrap();
        hot.hot = Some(37);
        assert_eq!(disk(Some(hot)).verdict().0, Verdict::Watch);
    }

    #[test]
    fn sata_is_read() {
        // The upper bytes hold something else: real answers of a Seagate disk.
        let b = table(&[(0x05, 99, 317), (0x09, 76, 260_004_435_219_270), (0xC2, 22, 64_424_509_462), (0xC5, 100, 0), (0xF1, 100, 2_000_000)]);
        let h = smart(&b, "ST1000LM049", true).unwrap();
        assert_eq!((h.replaced, h.hours, h.temp, h.written), (Some(317), Some(21_318), Some(22), Some(1_024_000_000)));
        let (v, why) = disk(Some(h)).verdict();
        assert_eq!(v, Verdict::Watch);
        assert!(why[0].contains("317"));
        assert!(smart(&[0; 512], "X", true).is_none() && smart(&[1; 9], "X", true).is_none());
    }

    #[test]
    fn unknown_makers_get_no_guesses() {
        let b = table(&[(0x05, 100, 0), (0xF1, 100, 1000), (0xB1, 80, 5), (0xC5, 100, 1)]);
        let h = smart(&b, "NONAME SSD", false).unwrap();
        assert_eq!((h.written, h.used, h.pending, h.temp), (None, None, None, None));
        let h = smart(&b, "Samsung SSD 870 EVO", false).unwrap();
        assert_eq!((h.written, h.used), (Some(512_000), Some(20)));
    }

    #[test]
    fn disk_says_it_is_failing() {
        let h = Health { failing: Some(true), replaced: Some(5), ..Default::default() };
        let (v, why) = disk(Some(h)).verdict();
        assert_eq!((v, why.len()), (Verdict::Bad, 2));
        assert_eq!(disk(None).verdict().0, Verdict::Unknown);
        assert_eq!(disk(Some(Health::default())).verdict().0, Verdict::Unknown);
    }

    #[test]
    fn standard_statistics_win() {
        let mut h = Health { hours: Some(1), used: Some(1), ..Default::default() };
        let mut b = vec![0; 512];
        b[2] = 1;
        put(&mut b, 16, 0xC0 << 56 | 500);
        put(&mut b, 24, 0x80 << 56 | 7);
        statistics(&mut h, 1, &b);
        // Hours are filled in, the written amount is marked as not valid.
        assert_eq!((h.hours, h.written), (Some(500), None));
        statistics(&mut h, 7, &b);
        assert_eq!(h.used, Some(1));
        b[2] = 4;
        put(&mut b, 8, 0xC0 << 56 | 167);
        statistics(&mut h, 4, &b);
        assert_eq!(h.errors, Some(167));
    }

    #[test]
    fn links() {
        let mut b = vec![0; 512];
        (b[152], b[154]) = (0b1110, 0b0100);
        let l = sata_link(&b).unwrap();
        assert_eq!((l, l.full(), l.ceiling()), (Link::Sata { now: 2, max: 3 }, false, 300.0));
        assert!(sata_link(&[0; 512]).is_none());
        let l = Link::Pcie { now: (3, 4), max: (4, 4) };
        assert!(!l.full() && (l.ceiling() - 3938.4).abs() < 1.0);
        assert!(Disk { link: Some(l), ..disk(None) }.note().unwrap().contains("PCIe 4.0 x4"));
    }

    #[test]
    fn texts() {
        assert_eq!(number(1_234_567), "1\u{a0}234\u{a0}567");
        assert_eq!((size(1_000_204_886_016), size(500_107_862_016), size(5_000_000)), ("1 ТБ".into(), "500 ГБ".into(), "5 МБ".into()));
        assert_eq!((hours(5), hours(100), hours(21_318)), ("5 ч".into(), "4 дн".into(), "2,4 года".into()));
        assert_eq!((hours(8760), hours(8760 * 3), hours(8760 * 12)), ("1 год".into(), "3 года".into(), "12 лет".into()));
    }
}
