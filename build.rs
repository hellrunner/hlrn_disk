//! Puts the icon into the exe. Written by hand as a .res file: the toolchain has no resource compiler.
use std::{env, fs, path::Path};

fn entry(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for n in [0xFFFF, kind, 0xFFFF, id] {
        out.extend(n.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes()); // data version
    out.extend((if kind == 0 { 0u16 } else { 0x1010 }).to_le_bytes()); // memory flags
    out.extend((if kind == 0 { 0u16 } else { 0x0409 }).to_le_bytes()); // language
    out.extend([0; 8]);
    out.extend(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn main() {
    println!("cargo:rerun-if-changed=assets");

    let out = env::var("OUT_DIR").unwrap();
    fs::copy("assets/icon.rgba", Path::new(&out).join("icon.rgba")).expect("window icon");
    let ico = fs::read("assets/icon.ico").expect("icon");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut res = vec![];
    entry(&mut res, 0, 0, &[]);
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let e = &ico[6 + i * 16..22 + i * 16];
        let size = u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
        let at = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
        let id = i as u16 + 1;
        entry(&mut res, 3, id, &ico[at..at + size]);
        group.extend(&e[..12]);
        group.extend(id.to_le_bytes());
    }
    entry(&mut res, 14, 1, &group);
    let path = Path::new(&out).join("icon.res");
    fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}
