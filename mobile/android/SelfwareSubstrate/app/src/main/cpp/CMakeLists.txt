cmake_minimum_required(VERSION 3.22.1)
project(selfware_mobile_jni LANGUAGES C)

set(SELFWARE_MOBILE_INCLUDE_DIR
    "${CMAKE_CURRENT_LIST_DIR}/../../../../../../../crates/selfware-mobile/include"
)
set(SELFWARE_RUST_SO
    "${CMAKE_CURRENT_LIST_DIR}/../jniLibs/${ANDROID_ABI}/libselfware_mobile.so"
)

add_library(selfware_mobile SHARED IMPORTED)
set_target_properties(selfware_mobile PROPERTIES
    IMPORTED_LOCATION "${SELFWARE_RUST_SO}"
    IMPORTED_NO_SONAME TRUE
)

add_library(selfware_mobile_jni SHARED
    selfware_jni.c
)
target_include_directories(selfware_mobile_jni PRIVATE
    "${SELFWARE_MOBILE_INCLUDE_DIR}"
)
target_compile_options(selfware_mobile_jni PRIVATE
    -std=c99
    -Wall
    -Wextra
    -Werror
)
target_link_options(selfware_mobile_jni PRIVATE
    -Wl,-z,max-page-size=16384
    -Wl,-z,common-page-size=16384
)
target_link_libraries(selfware_mobile_jni
    selfware_mobile
)
