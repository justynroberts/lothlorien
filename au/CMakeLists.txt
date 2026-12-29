# Lothlorien as an Audio Unit (AUv2), for Logic Pro and GarageBand.
#
# nih-plug has no Audio Unit support, so this wraps the CLAP that
# `cargo xtask bundle-universal lothlorien --release` already built: free-audio/clap-wrapper
# compiles a small AUv2 shell and the CLAP is copied, untouched, into
# Lothlorien.component/Contents/PlugIns/Lothlorien.clap.
#
# Use ./build.sh, or by hand:
#   cmake -S au -B au/build -DCMAKE_BUILD_TYPE=Release
#   cmake --build au/build -j8
#   -> au/build/Lothlorien.component

cmake_minimum_required(VERSION 3.21)

if (NOT APPLE)
    message(FATAL_ERROR "The Audio Unit is macOS only.")
endif ()

# Before project(), or the component needs the newest macOS.
set(CMAKE_OSX_DEPLOYMENT_TARGET "11.0" CACHE STRING "Minimum macOS version" FORCE)
if (NOT CMAKE_BUILD_TYPE)
    set(CMAKE_BUILD_TYPE Release CACHE STRING "" FORCE)
endif ()

# ---- The CLAP to wrap ------------------------------------------------------
get_filename_component(LOTHLORIEN_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/.." ABSOLUTE)
set(LOTHLORIEN_CLAP "${LOTHLORIEN_ROOT}/target/bundled/Lothlorien.clap"
        CACHE PATH "The built Lothlorien.clap bundle")
set(_clap_binary "${LOTHLORIEN_CLAP}/Contents/MacOS/Lothlorien")
if (NOT EXISTS "${_clap_binary}")
    message(FATAL_ERROR "No CLAP at ${LOTHLORIEN_CLAP}.\n"
            "Build it first: cargo xtask bundle-universal lothlorien --release (or run au/build.sh).")
endif ()

# The shell is built for exactly the architectures the CLAP has, so a universal CLAP
# gives a universal component and a one-architecture CLAP never gets a half that cannot load it.
if (NOT CMAKE_OSX_ARCHITECTURES)
    execute_process(COMMAND lipo -archs "${_clap_binary}"
            OUTPUT_VARIABLE _archs OUTPUT_STRIP_TRAILING_WHITESPACE
            RESULT_VARIABLE _lipo_result)
    if (NOT _lipo_result EQUAL 0 OR _archs STREQUAL "")
        message(FATAL_ERROR "Could not read the architectures of ${_clap_binary}")
    endif ()
    string(REPLACE " " ";" _archs "${_archs}")
    set(CMAKE_OSX_ARCHITECTURES "${_archs}" CACHE STRING "Taken from the CLAP" FORCE)
endif ()
message(STATUS "Lothlorien AU: wrapping ${LOTHLORIEN_CLAP} for ${CMAKE_OSX_ARCHITECTURES}")

# The version lives in Cargo.toml only.
file(STRINGS "${LOTHLORIEN_ROOT}/Cargo.toml" _version_line REGEX "^version *= *\"[0-9.]+\"" LIMIT_COUNT 1)
string(REGEX REPLACE "^version *= *\"([0-9.]+)\".*" "\\1" LOTHLORIEN_VERSION "${_version_line}")
if (NOT LOTHLORIEN_VERSION MATCHES "^[0-9]+\\.[0-9]+\\.[0-9]+$")
    message(FATAL_ERROR "Could not read the version from Cargo.toml")
endif ()

project(LothlorienAU VERSION ${LOTHLORIEN_VERSION} LANGUAGES C CXX OBJC OBJCXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

# ---- clap-wrapper, pinned ---------------------------------------------------
# v0.18.0. It fetches its own pinned SDKs (CLAP 1.2.10, Apple AudioUnitSDK 1.1.0).
# Moving this pin can change how saved AU sessions are read: test old sessions before you do.
set(CLAP_WRAPPER_DOWNLOAD_DEPENDENCIES ON CACHE BOOL "" FORCE)
set(CLAP_WRAPPER_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(CLAP_WRAPPER_COPY_AFTER_BUILD OFF CACHE BOOL "" FORCE)

include(FetchContent)
FetchContent_Declare(clap-wrapper
        GIT_REPOSITORY https://github.com/free-audio/clap-wrapper.git
        GIT_TAG c3a2531a5e66572b4246fc64271e2103d0de37bb) # v0.18.0
FetchContent_MakeAvailable(clap-wrapper)

# ---- The component ----------------------------------------------------------
# The identity below is what Logic sessions store. NEVER change the type, subtype,
# manufacturer code or bundle identifier: a session saved with the old ones will not find the plug-in.
add_library(lothlorien_au MODULE)
set_target_properties(lothlorien_au PROPERTIES LIBRARY_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}")

target_add_auv2_wrapper(
        TARGET lothlorien_au
        OUTPUT_NAME "Lothlorien"
        BUNDLE_IDENTIFIER "com.fintonlabs.lothlorien"
        BUNDLE_VERSION "${LOTHLORIEN_VERSION}"

        INSTRUMENT_TYPE "aufx"
        SUBTYPE_CODE "Loth"
        MANUFACTURER_CODE "Fntl"
        MANUFACTURER_NAME "Fintonlabs"

        MACOS_EMBEDDED_CLAP_LOCATION "${LOTHLORIEN_CLAP}"
)
