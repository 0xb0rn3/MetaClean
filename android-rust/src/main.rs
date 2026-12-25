fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|value| value == "--explain") {
        if args.len() != 2 {
            eprintln!("Usage: metaclean --explain <fingerprint-manifest.json>");
            std::process::exit(2);
        }
        let path = std::path::Path::new(&args[1]);
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("Could not read fingerprint manifest: {error}");
                std::process::exit(2);
            }
        };
        let fingerprints: Vec<metaclean_android::dedup::MediaFingerprint> = match serde_json::from_str(&source) {
            Ok(fingerprints) => fingerprints,
            Err(error) => {
                eprintln!("Invalid fingerprint manifest: {error}");
                std::process::exit(2);
            }
        };
        let report = metaclean_android::dedup::scan(
            &fingerprints,
            metaclean_android::dedup::DEFAULT_REVIEW_THRESHOLD,
        );
        println!("{}", metaclean_android::dedup::format_explanation(&report));
        return;
    }

    if let Err(error) = metaclean_android::desktop::run() {
        eprintln!("MetaClean stopped: {error}");
        std::process::exit(1);
    }
}
