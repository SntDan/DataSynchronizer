#![cfg_attr(windows, windows_subsystem = "windows")]
mod bridge;
mod tree;

fn main() -> Result<(), cxx::Exception> {
    let code = bridge::ffi::run()?;
    std::process::exit(code);
}
