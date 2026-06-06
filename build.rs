use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    capnpc::CompilerCommand::new()
        .src_prefix("proto")
        .file("proto/handrail.capnp")
        .run()
        .expect("compiling Cap'n Proto schema");
    println!("cargo:rerun-if-changed=proto/handrail.capnp");

    if std::env::var_os("CARGO_FEATURE_GUI").is_some() {
        CxxQtBuilder::new_qml_module(
            QmlModule::new("com.handrail.app")
                .qml_file("qml/Handrail/Main.qml")
                .qml_file("qml/Handrail/Theme.qml")
                .qml_file("qml/Handrail/components/MetricCard.qml"),
        )
        .qt_module("Network")
        .files(["src/gui/qobjects.rs"])
        .build();

        println!("cargo:rerun-if-changed=qml/Handrail/Main.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/Theme.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/MetricCard.qml");
        println!("cargo:rerun-if-changed=src/gui/qobjects.rs");
    }
}
