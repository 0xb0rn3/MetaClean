fn main() {
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_VISUAL_AI");
    if std::env::var_os("CARGO_FEATURE_VISUAL_AI").is_some() {
        let model = std::path::Path::new("models/mnv3s_feat_fp16.onnx");
        println!("cargo:rerun-if-changed={}", model.display());
        if !model.is_file() {
            panic!(
                "The offline visual AI model is missing. Run scripts/fetch-vision-model.sh (or fetch-vision-model.ps1 on Windows) before compiling with the visual-ai feature."
            );
        }
    }
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer);
    slint_build::compile_with_config("ui/main.slint", config)
        .expect("MetaClean Slint interface compilation failed");
}
