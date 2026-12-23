use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn find_rc() -> Option<PathBuf> {
    if let Some(path) = env::var_os("RC").map(PathBuf::from)
        && path.is_file()
    {
        return Some(path);
    }

    if let Some(path) = env::var_os("PATH") {
        for folder in env::split_paths(&path) {
            let candidate = folder.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let kits = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .map(|root| root.join("Windows Kits").join("10").join("bin"))?;
    let mut versions: Vec<_> = fs::read_dir(kits)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    versions.sort();
    versions.reverse();
    versions
        .into_iter()
        .map(|version| version.join("x64").join("rc.exe"))
        .find(|path| path.is_file())
}

fn main() {
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }

    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let icon = manifest.join("assets").join("playbox.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed=build.rs");

    let out = PathBuf::from(env::var_os("OUT_DIR").expect("out dir"));
    let script = out.join("playbox-icon.rc");
    let resource = out.join("playbox-icon.res");
    fs::write(&script, "1 ICON \"assets/playbox.ico\"\r\n").expect("write icon resource script");

    let compiler = find_rc().unwrap_or_else(|| {
        panic!("No se encontró rc.exe del SDK de Windows para incrustar el icono de Playbox.")
    });
    let status = Command::new(compiler)
        .arg("/nologo")
        .arg(format!("/fo{}", resource.display()))
        .arg(&script)
        .current_dir(Path::new(&manifest))
        .status()
        .expect("run Windows resource compiler");
    assert!(status.success(), "No se pudo compilar el icono de Playbox.");

    println!("cargo:rustc-link-arg={}", resource.display());
}
