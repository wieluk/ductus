//! On Android, Qt loads this crate as a shared library and calls its main.

// Linked for its Qt type registrations, which cxx-qt initializes at startup.
extern crate cxx_qt_lib;

// cxx bridges are unsafe FFI by nature.
mod convert;
mod engine;
#[allow(unsafe_code)]
mod ffi;
mod import;
mod library;
mod models;
mod recognize;
mod saver;
mod scans;
mod search;
mod update;
mod worker;

pub fn run() -> i32 {
    // "Open with Ductus" passes the files as arguments.
    let files = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    ffi::qobject::run_app("", files)
}

/// Qt's Android loader calls this with the path of this library as argv[0].
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn main(argc: i32, argv: *const *const std::ffi::c_char) -> i32 {
    let program = if argc > 0 && !argv.is_null() {
        // SAFETY: the loader passes argc valid C strings that outlive this call.
        unsafe { std::ffi::CStr::from_ptr(*argv) }
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    };
    // Files to open come in Android intents, which app.cpp reads.
    ffi::qobject::run_app(&program, Vec::new())
}
