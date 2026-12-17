fn main() {
    slint_build::compile("ui/main.slint")
        .expect("MetaClean Slint interface compilation failed");
}
