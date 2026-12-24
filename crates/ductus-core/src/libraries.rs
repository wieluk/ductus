use std::path::PathBuf;

/// Where a library the app ships may be: the file or folder that the environment variable `env`
/// names (development, tests), next to the program (Windows), in ../lib (Flatpak), a framework
/// (iOS), and last just its name, for the system's search path (Android's app libraries, system installs).
pub fn library_paths(name: &str, env: &str) -> Vec<PathBuf> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let file = format!("{DLL_PREFIX}{name}{DLL_SUFFIX}");
    let mut out = Vec::new();
    if let Some(path) = std::env::var_os(env).map(PathBuf::from) {
        out.push(if path.is_dir() {
            path.join(&file)
        } else {
            path
        });
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        out.push(dir.join(&file));
        out.push(dir.join("../lib").join(&file));
        out.push(dir.join(format!("Frameworks/{name}.framework/{name}")));
    }
    out.retain(|path| path.exists());
    out.push(file.into());
    out
}
