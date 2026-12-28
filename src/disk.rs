//! Finds the disks and reads their health. Every disk is opened with no access rights at all:
//! Windows then answers questions, but reading or writing the disk through such a handle is impossible.
use crate::model::{self, Bus, Disk, Health, Link};
use std::collections::BTreeMap;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::{CloseHandle, DEVPROPKEY, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::core::{GUID, HSTRING, PCWSTR};

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl Handle {
    fn open(path: &str) -> Option<Self> {
        unsafe { CreateFileW(&HSTRING::from(path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok().map(Self) }
    }

    fn ask(&self, code: u32, input: &[u8], room: usize) -> Option<Vec<u8>> {
        let mut out = vec![0u8; room];
        let mut got = 0;
        let from = (!input.is_empty()).then_some(input.as_ptr().cast());
        unsafe { DeviceIoControl(self.0, code, from, input.len() as u32, Some(out.as_mut_ptr().cast()), room as u32, Some(&mut got), None).ok()? };
        out.truncate(got as usize);
        Some(out)
    }

    fn property(&self, id: i32) -> Option<Vec<u8>> {
        let mut q = [0u8; 12];
        q[..4].copy_from_slice(&id.to_le_bytes());
        self.ask(IOCTL_STORAGE_QUERY_PROPERTY, &q, 1024)
    }

    /// One 512-byte page from an NVMe or SATA disk.
    fn page(&self, protocol: u32, kind: u32, page: u32, sub: u32) -> Option<Vec<u8>> {
        const HEAD: usize = 8 + 40;
        let mut q = [0u8; HEAD];
        // What to ask: STORAGE_PROPERTY_QUERY with STORAGE_PROTOCOL_SPECIFIC_DATA inside.
        for (at, n) in [(0, StorageDeviceProtocolSpecificProperty.0 as u32), (8, protocol), (12, kind), (16, page), (20, sub), (24, 40), (28, 512)] {
            q[at..at + 4].copy_from_slice(&n.to_le_bytes());
        }
        self.ask(IOCTL_STORAGE_QUERY_PROPERTY, &q, HEAD + 512)?.get(HEAD..HEAD + 512).map(<[u8]>::to_vec)
    }
}

const ATA: u32 = 2;
const NVME: u32 = 3;
const IDENTIFY: u32 = 1;
const LOG: u32 = 2;

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}

/// A zero-terminated text at the offset stored at `at`.
fn text_at(b: &[u8], at: usize) -> String {
    let from = u32_at(b, at) as usize;
    if from == 0 || from >= b.len() {
        return String::new();
    }
    let s: Vec<u8> = b[from..].iter().copied().take_while(|c| *c != 0).collect();
    String::from_utf8_lossy(&s).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// FNV-1a: only to tell disks apart without storing serial numbers.
fn key(text: &str) -> String {
    format!("{:016x}", text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)))
}

/// Disk number -> letters of its volumes.
fn letters() -> BTreeMap<u32, Vec<char>> {
    let mut out: BTreeMap<u32, Vec<char>> = BTreeMap::new();
    let mask = unsafe { GetLogicalDrives() };
    for letter in (0..26u8).filter(|i| mask >> i & 1 == 1).map(|i| (b'A' + i) as char) {
        // 2 and 3: removable and fixed. Network drives must not be touched, they may hang.
        let kind = unsafe { GetDriveTypeW(&HSTRING::from(format!("{letter}:\\"))) };
        if !(2..=3).contains(&kind) {
            continue;
        }
        let Some(b) = Handle::open(&format!(r"\\.\{letter}:")).and_then(|h| h.ask(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], 1024)) else { continue };
        // A volume over several disks says nothing about any of them, so it is left out.
        if u32_at(&b, 0) == 1 {
            out.entry(u32_at(&b, 8)).or_default().push(letter);
        }
    }
    out
}

fn interfaces() -> Vec<String> {
    let mut len = 0;
    unsafe {
        let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
        if CM_Get_Device_Interface_List_SizeW(&mut len, &GUID_DEVINTERFACE_DISK, PCWSTR::null(), flags) != CR_SUCCESS {
            return vec![];
        }
        // Room for a disk plugged in between the two calls.
        let mut buf = vec![0u16; len as usize + 1024];
        if CM_Get_Device_Interface_ListW(&GUID_DEVINTERFACE_DISK, PCWSTR::null(), &mut buf, flags) != CR_SUCCESS {
            return vec![];
        }
        buf.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

fn node_number(node: u32, pid: u32) -> Option<u32> {
    // DEVPKEY_PciDevice_*
    let key = DEVPROPKEY { fmtid: GUID::from_u128(0x3ab22e31_8264_4b4e_9af5_a8d2d8e33e62), pid };
    let (mut kind, mut b, mut len) = (Default::default(), [0u8; 4], 4);
    let r = unsafe { CM_Get_DevNode_PropertyW(node, &key, &mut kind, Some(b.as_mut_ptr()), &mut len, 0) };
    (r == CR_SUCCESS && len == 4).then(|| u32::from_le_bytes(b))
}

/// Goes up from the disk to its controller on the PCIe bus.
fn pcie(path: &str) -> Option<Link> {
    unsafe {
        let (mut kind, mut buf, mut len) = (Default::default(), [0u16; 512], 1024);
        if CM_Get_Device_Interface_PropertyW(&HSTRING::from(path), &DEVPKEY_Device_InstanceId, &mut kind, Some(buf.as_mut_ptr().cast()), &mut len, 0) != CR_SUCCESS {
            return None;
        }
        let mut node = 0;
        if CM_Locate_DevNodeW(&mut node, PCWSTR(buf.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
            return None;
        }
        for _ in 0..4 {
            // 9..=12: speed and width now, the best speed and width.
            if let (Some(s), Some(w), Some(ms), Some(mw)) = (node_number(node, 9), node_number(node, 10), node_number(node, 11), node_number(node, 12)) {
                return (s > 0 && w > 0).then_some(Link::Pcie { now: (s as u8, w as u8), max: (ms as u8, mw as u8) });
            }
            let mut up = 0;
            if CM_Get_Parent(&mut up, node, 0) != CR_SUCCESS {
                return None;
            }
            node = up;
        }
        None
    }
}

fn sata_health(h: &Handle, model: &str, hdd: bool) -> Option<Health> {
    let answer = h.ask(IOCTL_STORAGE_PREDICT_FAILURE, &[], 516)?;
    let failing = Some(u32_at(&answer, 0) != 0);
    // Without the table the disk's own forecast is still worth having.
    let mut health = answer.get(4..).and_then(|b| model::smart(b, model, hdd)).unwrap_or_default();
    health.failing = failing;
    for page in [1u8, 4, 5, 7] {
        if let Some(b) = h.page(ATA, LOG, 4, page.into()) {
            model::statistics(&mut health, page, &b);
        }
    }
    Some(health)
}

fn nvme_health(h: &Handle) -> Option<Health> {
    let mut health = model::nvme(&h.page(NVME, LOG, 2, 0)?)?;
    let b = h.property(StorageDeviceTemperatureProperty.0);
    health.hot = b.and_then(|b| b.get(10..12).map(|b| i32::from(i16::from_le_bytes([b[0], b[1]])))).filter(|t| (40..=120).contains(t));
    Some(health)
}

fn read(path: &str, letters: &BTreeMap<u32, Vec<char>>) -> Option<Disk> {
    let h = Handle::open(path)?;
    let number = u32_at(&h.ask(IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], 12)?, 4);
    // STORAGE_DEVICE_DESCRIPTOR: maker, model, version and serial number are offsets, then comes the bus.
    let d = h.property(StorageDeviceProperty.0)?;
    let (maker, model, serial) = (text_at(&d, 12), text_at(&d, 16), text_at(&d, 24));
    let bus = match u32_at(&d, 28) {
        17 => Bus::Nvme,
        3 | 11 => Bus::Sata,
        7 => Bus::Usb,
        // Virtual disks and Storage Spaces are not real devices.
        14..=16 => return None,
        _ => Bus::Other,
    };
    let name = if bus == Bus::Usb && !maker.is_empty() && !model.starts_with(&maker) { format!("{maker} {model}") } else { model };
    let size = h.ask(IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256).and_then(|b| b.get(24..32).map(|b| u64::from_le_bytes(b.try_into().unwrap()))).unwrap_or(0);
    // An empty card reader slot.
    if size == 0 {
        return None;
    }
    let hdd = h.property(StorageDeviceSeekPenaltyProperty.0).and_then(|b| b.get(8).map(|x| *x != 0));
    let identify = if bus == Bus::Nvme { None } else { h.page(ATA, IDENTIFY, 0, 0) };
    let health = nvme_health(&h).or_else(|| sata_health(&h, &name, hdd.unwrap_or(false)));
    let link = match bus {
        Bus::Nvme => pcie(path),
        Bus::Sata => identify.as_deref().and_then(model::sata_link),
        _ => None,
    };
    let key = key(&format!("{name}|{serial}|{size}"));
    Some(Disk { number, name: if name.is_empty() { format!("Диск {number}") } else { name }, bus, size, hdd, letters: letters.get(&number).cloned().unwrap_or_default(), link, health, key })
}

pub fn scan() -> Vec<Disk> {
    let letters = letters();
    let mut list: Vec<Disk> = interfaces().iter().filter_map(|p| read(p, &letters)).collect();
    // The system disk first, then by letter; disks without letters last.
    list.sort_by_key(|d| (d.letters.first().copied().unwrap_or('~'), d.number));
    list
}
