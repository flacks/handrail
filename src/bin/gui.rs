use cxx_qt::casting::Upcast;
use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QQmlEngine, QString, QUrl};
use std::pin::Pin;
use std::process;

unsafe extern "C" {
    fn handrail_register_qml_types();
}

pub mod gui {
    pub use handrail::gui::*;
}

fn main() {
    let mut app = QGuiApplication::new();
    unsafe { handrail_register_qml_types() };

    let mut engine = QQmlApplicationEngine::new();

    if let Some(mut engine) = engine.as_mut() {
        {
            let mut qml_engine: Pin<&mut QQmlEngine> = engine.as_mut().upcast_pin();
            qml_engine
                .as_mut()
                .set_output_warnings_to_standard_error(true);
        }

        engine
            .as_mut()
            .add_import_path(&QString::from("qrc:/qt/qml"));
        engine
            .as_mut()
            .on_object_creation_failed(move |_, url| {
                eprintln!("failed to load Handrail QML root object: {url}");
                process::exit(1);
            })
            .release();
        engine.load(&QUrl::from(
            "qrc:/qt/qml/com/handrail/app/qml/Handrail/Main.qml",
        ));
    }

    if let Some(engine) = engine.as_mut() {
        let engine: Pin<&mut QQmlEngine> = engine.upcast_pin();
        engine.on_quit(|_| {}).release();
    }

    if let Some(app) = app.as_mut() {
        app.exec();
    }
}
