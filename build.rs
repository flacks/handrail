use cxx_qt_build::{CxxQtBuilder, QmlModule};
use std::path::{Path, PathBuf};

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

        if std::env::var("PROFILE").as_deref() == Ok("release") {
            link_cxx_qt_initializer_objects();
        }
    }
}

fn link_cxx_qt_initializer_objects() {
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    link_public_initializer_objects(&out_dir);

    for (_, manifest_path) in std::env::vars_os()
        .filter(|(name, _)| name.to_string_lossy().ends_with("_CXX_QT_MANIFEST_PATH"))
    {
        let manifest_path = PathBuf::from(manifest_path);
        let Some(out_dir) = manifest_path.parent().and_then(Path::parent) else {
            continue;
        };

        link_public_initializer_objects(out_dir);
    }
}

fn link_public_initializer_objects(out_dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(out_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };

            if file_name.ends_with("-public-initializer.o")
                || file_name.ends_with("-init.o")
                || file_name.ends_with("-plugin.o")
                || file_name.ends_with("_plugin.o")
                || file_name.ends_with("_qmltyperegistration.o")
                || file_name.contains("-qml_module_resources_")
                || file_name.ends_with("-qmlcache_loader.o")
                || file_name.ends_with(".qml.o")
            {
                println!("cargo:rustc-link-arg={}", path.display());
            }
        }
    }
}
