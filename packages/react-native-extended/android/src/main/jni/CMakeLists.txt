cmake_minimum_required(VERSION 3.22.1)
project(rnx_extended_cxxmodule LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

get_filename_component(RNX_PACKAGE_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../../../.." ABSOLUTE)
set(RNX_CPP_DIR "${RNX_PACKAGE_ROOT}/cpp")
set(RNX_FFI_LIB "${CMAKE_CURRENT_SOURCE_DIR}/../jniLibs/${ANDROID_ABI}/librnx_ffi.a")

if(NOT EXISTS "${RNX_FFI_LIB}")
  message(FATAL_ERROR
    "Missing prebuilt Rust library '${RNX_FFI_LIB}'. Run 'pnpm build:android' before Gradle build.")
endif()

add_library(rnx_ffi STATIC IMPORTED)
set_target_properties(rnx_ffi PROPERTIES IMPORTED_LOCATION "${RNX_FFI_LIB}")

find_package(ReactAndroid REQUIRED CONFIG)
find_package(fbjni REQUIRED CONFIG)

add_library(rnx_extended_cxxmodule SHARED
  "${RNX_CPP_DIR}/RnxExtendedBridge.cpp"
  "${RNX_CPP_DIR}/RnxExtendedTurboModule.cpp"
  "${CMAKE_CURRENT_SOURCE_DIR}/RnxAndroidDownloaderJni.cpp"
)

target_compile_features(rnx_extended_cxxmodule PRIVATE cxx_std_20)

target_include_directories(rnx_extended_cxxmodule PUBLIC
  "${RNX_CPP_DIR}"
  "${RNX_CPP_DIR}/include"
)

target_compile_definitions(rnx_extended_cxxmodule PRIVATE RNX_REACT_NATIVE_JSI=1)

target_link_libraries(rnx_extended_cxxmodule
  rnx_ffi
  ReactAndroid::jsi
  ReactAndroid::reactnative
  fbjni::fbjni
  log
)

target_link_options(rnx_extended_cxxmodule PRIVATE "-Wl,-z,max-page-size=16384")
