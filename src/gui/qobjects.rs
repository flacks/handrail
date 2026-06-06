use core::pin::Pin;
use cxx_qt_lib::QString;

#[cxx_qt::bridge(namespace = "handrail")]
pub mod ffi {
    impl cxx_qt::Threading for HandrailAppModel {}

    #[namespace = ""]
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    unsafe extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, connection_status)]
        #[qproperty(QString, active_mode)]
        #[qproperty(bool, connected)]
        type HandrailAppModel = super::HandrailAppModelRust;

        #[qinvokable]
        #[cxx_name = "setMode"]
        fn set_mode(self: Pin<&mut HandrailAppModel>, mode: &QString);
    }
}

#[derive(Default)]
pub struct HandrailAppModelRust {
    connection_status: QString,
    active_mode: QString,
    connected: bool,
}

impl ffi::HandrailAppModel {
    pub fn set_mode(mut self: Pin<&mut Self>, mode: &QString) {
        self.as_mut().set_active_mode(mode.clone());
    }
}
