# Turns the Rust library into an iOS app: Qt for iOS is static, and its CMake files know which
# plugins and QML modules have to be linked in. build-app.sh calls it.
cmake_minimum_required(VERSION 3.21)
project(Ductus LANGUAGES CXX)

set(modules Core Gui Widgets Network Multimedia Qml Quick QuickControls2 Svg)
if(DUCTUS_TEST_HOOKS)
  list(APPEND modules Test)
endif()
find_package(Qt6 6.10 REQUIRED COMPONENTS ${modules})

# Ductus' QML is compiled into the library; Qt looks here for the modules it imports.
set(QT_QML_IMPORT_SCANNER_EXTRA_ROOT_PATHS ${CMAKE_CURRENT_SOURCE_DIR}/../../crates/ductus-qt/qml)
# data/app.ductus.Ductus.svg on white: iOS has no transparent icons.
set(icon ${CMAKE_CURRENT_SOURCE_DIR}/Assets.xcassets)
set_source_files_properties(${icon} PROPERTIES MACOSX_PACKAGE_LOCATION Resources)
qt_add_executable(Ductus MACOSX_BUNDLE app.cpp ${icon})
list(TRANSFORM modules PREPEND Qt6::)
# Whole: nothing refers to the parts that register Ductus' types and resources at startup.
target_link_libraries(Ductus PRIVATE -Wl,-force_load,${DUCTUS_LIBRARY} ${modules}
  "-framework Security" "-framework CoreFoundation" "-framework SystemConfiguration")
# Recording and playing need no FFmpeg; asking for the microphone is a plugin of its own.
qt_import_plugins(Ductus INCLUDE Qt6::QDarwinMicrophonePermissionPlugin EXCLUDE Qt6::QFFmpegMediaPlugin)

set_target_properties(Ductus PROPERTIES
  MACOSX_BUNDLE_INFO_PLIST ${CMAKE_CURRENT_SOURCE_DIR}/Info.plist
  XCODE_ATTRIBUTE_PRODUCT_BUNDLE_IDENTIFIER app.ductus.Ductus
  XCODE_ATTRIBUTE_ASSETCATALOG_COMPILER_APPICON_NAME AppIcon
  XCODE_ATTRIBUTE_TARGETED_DEVICE_FAMILY "1,2"
  XCODE_ATTRIBUTE_CODE_SIGNING_ALLOWED NO
  # Not linked: Ductus loads them when it needs them.
  XCODE_EMBED_FRAMEWORKS "${DUCTUS_FRAMEWORKS}")
