fn main() {
    capnpc::CompilerCommand::new()
        .src_prefix("proto")
        .file("proto/myo_mouse.capnp")
        .run()
        .expect("compiling Cap'n Proto schema");
    println!("cargo:rerun-if-changed=proto/myo_mouse.capnp");
}
