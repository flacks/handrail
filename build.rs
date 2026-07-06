use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    capnpc::CompilerCommand::new()
        .src_prefix("proto")
        .file("proto/handrail.capnp")
        .run()
        .expect("compiling Cap'n Proto schema");
    println!("cargo:rerun-if-changed=proto/handrail.capnp");

    if std::env::var_os("CARGO_FEATURE_GUI").is_some() {
        let builder = CxxQtBuilder::new_qml_module(
            QmlModule::new("com.handrail.app")
                .qml_file("qml/Handrail/Main.qml")
                .qml_file(QmlFile::from("qml/Handrail/Theme.qml").singleton(true))
                .qml_file("qml/Handrail/components/FineSlider.qml")
                .qml_file("qml/Handrail/components/GestureBindings.qml")
                .qml_file("qml/Handrail/components/LeapPreview.qml")
                .qml_file("qml/Handrail/components/MarqueeText.qml")
                .qml_file("qml/Handrail/components/MetricCard.qml")
                .qml_file("qml/Handrail/components/ScenarioCard.qml")
                .qml_file("qml/Handrail/components/StatusChip.qml")
                .qml_file("qml/Handrail/components/TelemetryRow.qml")
                .qml_file("qml/Handrail/pages/CalibrationPage.qml")
                .qml_file("qml/Handrail/pages/ScenarioLabPage.qml")
                .qml_file("qml/Handrail/pages/MissionControlPage.qml"),
        )
        .qt_module("Network")
        .files(["src/gui/qobjects.rs"]);
        with_qt_qml_pkg_config_flags(builder).build();

        println!("cargo:rerun-if-changed=qml/Handrail/Main.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/Theme.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/FineSlider.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/GestureBindings.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/LeapPreview.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/MarqueeText.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/MetricCard.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/ScenarioCard.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/StatusChip.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/components/TelemetryRow.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/pages/CalibrationPage.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/pages/ScenarioLabPage.qml");
        println!("cargo:rerun-if-changed=qml/Handrail/pages/MissionControlPage.qml");
        println!("cargo:rerun-if-changed=src/gui/qobjects.rs");
        println!("cargo:rerun-if-changed=src/gui/qml_registration.cpp");

        link_cxx_qt_initializer_objects();
    }
}

fn with_qt_qml_pkg_config_flags(builder: CxxQtBuilder) -> CxxQtBuilder {
    let output = Command::new("pkg-config")
        .args(["--cflags", "Qt6Qml"])
        .output()
        .expect("querying Qt6Qml compiler flags with pkg-config");

    if !output.status.success() {
        panic!(
            "pkg-config --cflags Qt6Qml failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let cflags = String::from_utf8_lossy(&output.stdout);
    unsafe {
        builder.cc_builder(|cc| {
            cc.file("src/gui/qml_registration.cpp");
            cc.opt_level(1);

            for flag in cflags.split_whitespace() {
                if let Some(include_dir) = flag.strip_prefix("-I") {
                    cc.include(include_dir);
                } else if let Some(define) = flag.strip_prefix("-D") {
                    if let Some((name, value)) = define.split_once('=') {
                        cc.define(name, Some(value));
                    } else {
                        cc.define(define, None);
                    }
                }
            }
        })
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
                println!("cargo:rustc-link-arg-bin=handrail-gui={}", path.display());
            }
        }
    }
}
