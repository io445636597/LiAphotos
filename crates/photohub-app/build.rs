fn main() {
    println!("cargo:rerun-if-changed=assets/liaphotos.rc");
    println!("cargo:rerun-if-changed=assets/liaphotos.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile_for("assets/liaphotos.rc", &["LiAphotos"], embed_resource::NONE)
            .manifest_required()
            .expect("could not embed the LiAphotos icon");
    }
}
