use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("PROFILE").as_deref() != Ok("release")
    {
        return;
    }

    let icon = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo provides OUT_DIR"))
        .join("neural-core.ico");
    fs::write(&icon, create_icon()).expect("could not write generated application icon");

    let icon_path = icon.to_string_lossy();
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(&icon_path)
        .set("ProductName", "NEURAL CORE")
        .set("FileDescription", "Global AI Command Center Tycoon")
        .set("InternalName", "neural-core")
        .set("OriginalFilename", "neural-core.exe")
        .set("CompanyName", "NEURAL CORE");
    resource
        .compile()
        .expect("could not compile Windows executable resources");
}

fn create_icon() -> Vec<u8> {
    const WIDTH: u32 = 32;
    const HEIGHT: u32 = 32;
    const XOR_BYTES: usize = (WIDTH * HEIGHT * 4) as usize;
    const AND_BYTES: usize = ((WIDTH + 31) / 32 * 4 * HEIGHT) as usize;
    const IMAGE_BYTES: usize = 40 + XOR_BYTES + AND_BYTES;

    let mut icon = Vec::with_capacity(22 + IMAGE_BYTES);
    icon.extend_from_slice(&0_u16.to_le_bytes());
    icon.extend_from_slice(&1_u16.to_le_bytes());
    icon.extend_from_slice(&1_u16.to_le_bytes());
    icon.extend_from_slice(&[WIDTH as u8, HEIGHT as u8, 0, 0]);
    icon.extend_from_slice(&1_u16.to_le_bytes());
    icon.extend_from_slice(&32_u16.to_le_bytes());
    icon.extend_from_slice(&(IMAGE_BYTES as u32).to_le_bytes());
    icon.extend_from_slice(&22_u32.to_le_bytes());

    icon.extend_from_slice(&40_u32.to_le_bytes());
    icon.extend_from_slice(&(WIDTH as i32).to_le_bytes());
    icon.extend_from_slice(&((HEIGHT * 2) as i32).to_le_bytes());
    icon.extend_from_slice(&1_u16.to_le_bytes());
    icon.extend_from_slice(&32_u16.to_le_bytes());
    icon.extend_from_slice(&0_u32.to_le_bytes());
    icon.extend_from_slice(&(XOR_BYTES as u32).to_le_bytes());
    icon.extend_from_slice(&0_i32.to_le_bytes());
    icon.extend_from_slice(&0_i32.to_le_bytes());
    icon.extend_from_slice(&0_u32.to_le_bytes());
    icon.extend_from_slice(&0_u32.to_le_bytes());

    for y in (0..HEIGHT).rev() {
        for x in 0..WIDTH {
            let core = (11..21).contains(&x) && (11..21).contains(&y);
            let trace = (x + y) % 9 == 0;
            let (red, green, blue) = if core {
                (225, 29, 72)
            } else if trace {
                (34, 211, 238)
            } else {
                (10, 10, 15)
            };
            icon.extend_from_slice(&[blue, green, red, 255]);
        }
    }
    icon.resize(22 + IMAGE_BYTES, 0);
    icon
}
