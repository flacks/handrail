#include <QtQml/qqml.h>

#include "handrail/src/gui/qobjects.cxxqt.h"

extern "C" void handrail_register_qml_types() {
  qmlRegisterType<handrail::HandrailAppModel>("com.handrail.app", 1, 0,
                                              "HandrailAppModel");
}
