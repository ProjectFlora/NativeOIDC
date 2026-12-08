# NativeOIDC Windows sample (C++): authorization code + PKCE through the
# system browser, against the published native-oidc-windows package.
#
# The package directory defaults to third_party/native-oidc-windows-0.10.0
# next to this file; point -DNATIVE_OIDC_PACKAGE at another extracted ZIP
# to build against a different version. See ../README.md.

cmake_minimum_required(VERSION 3.20)
project(native_oidc_sample LANGUAGES CXX)

if(NOT MSVC OR NOT CMAKE_SIZEOF_VOID_P EQUAL 8)
    message(FATAL_ERROR "NativeOIDC for Windows requires an x64 MSVC build")
endif()

set(NATIVE_OIDC_PACKAGE "${CMAKE_CURRENT_SOURCE_DIR}/third_party/native-oidc-windows-0.10.0"
    CACHE PATH "Extracted native-oidc-windows ZIP")

add_library(native_oidc SHARED IMPORTED)
set_target_properties(native_oidc PROPERTIES
    IMPORTED_IMPLIB "${NATIVE_OIDC_PACKAGE}/native_oidc.dll.lib"
    IMPORTED_LOCATION "${NATIVE_OIDC_PACKAGE}/native_oidc.dll"
    INTERFACE_INCLUDE_DIRECTORIES "${NATIVE_OIDC_PACKAGE}/include")

add_executable(native_oidc_sample main.cpp)
target_compile_features(native_oidc_sample PRIVATE cxx_std_20)
target_compile_options(native_oidc_sample PRIVATE /utf-8)
target_link_libraries(native_oidc_sample PRIVATE native_oidc windowsapp)
add_custom_command(TARGET native_oidc_sample POST_BUILD
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE:native_oidc>" "$<TARGET_FILE_DIR:native_oidc_sample>")