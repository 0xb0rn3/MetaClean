fn main() {
    if let Err(error) = metaclean_android::desktop::run() {
        eprintln!("MetaClean stopped: {error}");
        std::process::exit(1);
    }
}
