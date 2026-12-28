//! Made-up disks for `--demo`: for screenshots and for a safe look around. Nothing is read or written.
use crate::bench::Speeds;
use crate::model::{Attr, Bus, Disk, Health, Link, number, size};
use crate::store::Record;

fn attr(id: u8, name: &str, score: u8, raw: u64) -> Attr {
    Attr { id, name: name.into(), score: Some((score, score)), raw: number(raw) }
}

pub fn disks() -> Vec<Disk> {
    let row = |name: &str, raw: String| Attr { id: 0, name: name.into(), score: None, raw };
    let nvme = Health {
        temp: Some(41),
        hot: Some(80),
        used: Some(6),
        hours: Some(9200),
        starts: Some(1480),
        written: Some(38_400_000_000_000),
        read: Some(51_000_000_000_000),
        errors: Some(0),
        power_cuts: Some(12),
        spare: Some((100, 10)),
        attrs: vec![row("Запасные блоки", "100%".into()), row("Израсходовано ресурса", "6%".into()), row("Записано", size(38_400_000_000_000)), row("Включений", number(1480)), row("Ошибок данных", "0".into())],
        ..Default::default()
    };
    let ssd = Health {
        temp: Some(33),
        hot: Some(70),
        used: Some(12),
        hours: Some(14_100),
        written: Some(21_000_000_000_000),
        replaced: Some(0),
        errors: Some(0),
        failing: Some(false),
        attrs: vec![attr(0x05, "Заменённые секторы", 100, 0), attr(0x09, "Часы работы", 97, 14_100), attr(0xB1, "Износ ячеек", 88, 140)],
        ..Default::default()
    };
    let old = Health {
        temp: Some(38),
        hot: Some(55),
        hours: Some(31_500),
        written: Some(12_600_000_000_000),
        replaced: Some(48),
        pending: Some(3),
        lost: Some(0),
        failing: Some(false),
        attrs: vec![attr(0x05, "Заменённые секторы", 98, 48), attr(0x09, "Часы работы", 65, 31_500), attr(0xC5, "Подозрительные секторы", 100, 3)],
        ..Default::default()
    };
    let disk = |number, name: &str, bus, size, hdd, letter, link, health| Disk { number, name: name.into(), bus, size, hdd, letters: vec![letter], link, health, key: format!("demo{number}") };
    vec![
        disk(0, "Samsung SSD 980 PRO 1TB", Bus::Nvme, 1_000_204_886_016, Some(false), 'C', Some(Link::Pcie { now: (4, 4), max: (4, 4) }), Some(nvme)),
        disk(1, "Samsung SSD 870 EVO 500GB", Bus::Sata, 500_107_862_016, Some(false), 'D', Some(Link::Sata { now: 3, max: 3 }), Some(ssd)),
        disk(2, "WDC WD20EZRZ", Bus::Sata, 2_000_398_934_016, Some(true), 'E', Some(Link::Sata { now: 3, max: 3 }), Some(old)),
        disk(3, "Kingston DataTraveler", Bus::Usb, 62_000_000_000, None, 'F', None, None),
    ]
}

pub fn speeds() -> Speeds {
    Speeds { seq_read: 6842.0, seq_write: 4987.0, many_read: 798.0, many_write: 612.0, one_read: 82.4, one_write: 214.0 }
}

pub fn history() -> Vec<Record> {
    let old = Speeds { seq_read: 6790.0, seq_write: 5012.0, many_read: 771.0, many_write: 640.0, one_read: 80.1, one_write: 209.0 };
    vec![
        Record { disk: "demo0".into(), when: "02.11.2026 19:40".into(), letter: 'C', speeds: old },
        Record { disk: "demo0".into(), when: "20.12.2026 12:15".into(), letter: 'C', speeds: speeds() },
    ]
}
