fn main() {
    println!("cargo:rerun-if-changed=../assets/icon.ico");
    println!("cargo:rerun-if-changed=setup.rc");
    embed_resource::compile("setup.rc", embed_resource::NONE).manifest_optional().unwrap();
}