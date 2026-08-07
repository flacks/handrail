fn main() {
    capnpc::CompilerCommand::new()
        .src_prefix("proto")
        .file("proto/handrail.capnp")
        .run()
        .expect("compiling Cap'n Proto schema");
    println!("cargo:rerun-if-changed=proto/handrail.capnp");
}
