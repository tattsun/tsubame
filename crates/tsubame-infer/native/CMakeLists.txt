# Builds the pinned llama.cpp and tsubame's shim over it as static libraries.
#
# Driven by ../build.rs (feature `llama`); can also be run by hand:
#
#   cmake -S crates/tsubame-infer/native -B build/llama \
#         -DTSUBAME_LLAMA_SRC=$PWD/third_party/llama.cpp -DCMAKE_BUILD_TYPE=Release
#   cmake --build build/llama --config Release --target tsubame_llama
#
# Only llama.cpp's library targets are built: `llama` and the ggml backends
# it needs. Its tools, server, examples, tests and `common` library (which
# bring an HTTP client, a web UI and optional downloads) are switched off, and
# CMake is told not to fetch anything.
cmake_minimum_required(VERSION 3.16)
project(tsubame_llama C CXX)

if (NOT TSUBAME_LLAMA_SRC OR NOT EXISTS "${TSUBAME_LLAMA_SRC}/include/llama.h")
    message(FATAL_ERROR
        "TSUBAME_LLAMA_SRC must point to a llama.cpp checkout; run scripts/fetch-llama.sh")
endif()

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

# Never download during a build.
set(FETCHCONTENT_FULLY_DISCONNECTED ON CACHE BOOL "" FORCE)

# One directory for every static library, whatever the generator.
set(CMAKE_ARCHIVE_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/lib")
foreach (config RELEASE DEBUG RELWITHDEBINFO MINSIZEREL)
    set(CMAKE_ARCHIVE_OUTPUT_DIRECTORY_${config} "${CMAKE_BINARY_DIR}/lib")
endforeach()

function(tsubame_force name value)
    set(${name} ${value} CACHE BOOL "" FORCE)
endfunction()

tsubame_force(BUILD_SHARED_LIBS OFF)
tsubame_force(LLAMA_BUILD_COMMON OFF)
tsubame_force(LLAMA_BUILD_TESTS OFF)
tsubame_force(LLAMA_BUILD_TOOLS OFF)
tsubame_force(LLAMA_BUILD_EXAMPLES OFF)
tsubame_force(LLAMA_BUILD_SERVER OFF)
tsubame_force(LLAMA_BUILD_APP OFF)
tsubame_force(LLAMA_BUILD_UI OFF)
tsubame_force(LLAMA_USE_PREBUILT_UI OFF)
tsubame_force(LLAMA_CONNECT OFF)
tsubame_force(LLAMA_OPENSSL OFF)
tsubame_force(LLAMA_LLGUIDANCE OFF)
tsubame_force(LLAMA_BUILD_MTMD OFF)
tsubame_force(LLAMA_ALL_WARNINGS OFF)
tsubame_force(GGML_ALL_WARNINGS OFF)
tsubame_force(GGML_CCACHE OFF)
tsubame_force(GGML_BACKEND_DL OFF)
tsubame_force(GGML_RPC OFF)
# llama.cpp's own thread pool is used instead of OpenMP, so that the binary
# does not depend on an OpenMP runtime.
tsubame_force(GGML_OPENMP OFF)
tsubame_force(GGML_OPENMP_FETCH OFF)
# Apple's Accelerate is still used by the CPU backend; the separate BLAS
# backend adds nothing for a model this small.
tsubame_force(GGML_BLAS OFF)
# No GPU backend, on any system. The model runs in a process that may do
# nothing but compute (see `tsubame_ipc::worker`): on macOS that process
# cannot reach the GPU at all, and a Metal backend that is compiled in is
# initialised whether it is used or not, and fails there. The model is small
# enough for the CPU.
tsubame_force(GGML_METAL OFF)

# Which instructions the CPU backend may use. See the README of this crate.
set(TSUBAME_LLAMA_CPU "native" CACHE STRING "native, x86-64-v3 or baseline")
if (TSUBAME_LLAMA_CPU STREQUAL "native")
    tsubame_force(GGML_NATIVE ON)
else()
    tsubame_force(GGML_NATIVE OFF)
    if (TSUBAME_LLAMA_CPU STREQUAL "x86-64-v3")
        set(tsubame_wide ON)
    elseif (TSUBAME_LLAMA_CPU STREQUAL "baseline")
        set(tsubame_wide OFF)
    else()
        message(FATAL_ERROR "unknown TSUBAME_LLAMA_CPU '${TSUBAME_LLAMA_CPU}'")
    endif()
    # Ignored on architectures other than x86.
    tsubame_force(GGML_SSE42 ON)
    foreach (feature AVX AVX2 BMI2 FMA F16C)
        tsubame_force(GGML_${feature} ${tsubame_wide})
    endforeach()
    foreach (feature AVX_VNNI AVX512 AVX512_VBMI AVX512_VNNI AVX512_BF16)
        tsubame_force(GGML_${feature} OFF)
    endforeach()
endif()

# llama.cpp and ggml ask git for the commit of their source tree and compile
# it in. The pinned source is a plain directory, usually inside tsubame's own
# repository, so git would answer with tsubame's commit: the libraries would
# differ from one tsubame commit to the next and be recompiled every time.
# Stop git from looking above the source directory, and name the revision.
get_filename_component(tsubame_src_parent "${TSUBAME_LLAMA_SRC}" DIRECTORY)
set(ENV{GIT_CEILING_DIRECTORIES} "${tsubame_src_parent}")
set(LLAMA_BUILD_COMMIT "${TSUBAME_LLAMA_COMMIT}")
set(LLAMA_BUILD_NUMBER 0)

# MSVC: which C runtime the objects use is chosen by build.rs
# (CMAKE_MSVC_RUNTIME_LIBRARY), to match the Rust side. llama.cpp asks for
# an older CMake than the one that introduced that variable, which would
# switch it off for its directory: keep it on there too.
set(CMAKE_POLICY_DEFAULT_CMP0091 NEW)

# MSVC: Control Flow Guard, as for the Rust side; build.rs switches it on
# when the Rust code has it (`-C control-flow-guard` in .cargo/config.toml).
# Set here, before llama.cpp's directory, so that every one of its targets
# inherits it. For the static libraries built here, the compiler's flag is
# what counts: /guard:cf and /CETCOMPAT are linker flags, which rustc gives
# when it links the program; they are added for anything CMake itself
# would link. CI checks every object in the libraries for the compiler's
# mark (scripts/check-pe-imports.py --guarded-objects).
option(TSUBAME_LLAMA_GUARD "Compile with Control Flow Guard (MSVC)" OFF)
if (MSVC AND TSUBAME_LLAMA_GUARD)
    add_compile_options(/guard:cf)
    add_link_options(/guard:cf)
    # Shadow stacks exist on x86 and x64 only.
    if (CMAKE_C_COMPILER_ARCHITECTURE_ID MATCHES "^([xX]64|[xX]86)$")
        add_link_options(/CETCOMPAT)
    endif()
endif()

add_subdirectory("${TSUBAME_LLAMA_SRC}" llama.cpp EXCLUDE_FROM_ALL)

add_library(tsubame_llama STATIC tsubame_llama.cpp)
target_include_directories(tsubame_llama PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_compile_definitions(tsubame_llama PRIVATE "TSU_LLAMA_COMMIT=\"${TSUBAME_LLAMA_COMMIT}\"")
target_link_libraries(tsubame_llama PRIVATE llama)

# Tell build.rs what to link, in link order: the static libraries that exist
# in this configuration, then system libraries and frameworks.
set(tsubame_link "static=tsubame_llama\nstatic=llama\nstatic=ggml\n")
foreach (backend ggml-cpu)
    if (TARGET ${backend})
        string(APPEND tsubame_link "static=${backend}\n")
        add_dependencies(tsubame_llama ${backend})
    endif()
endforeach()
string(APPEND tsubame_link "static=ggml-base\n")
if (APPLE)
    string(APPEND tsubame_link "dylib=c++\n")
    foreach (framework Accelerate Foundation)
        string(APPEND tsubame_link "framework=${framework}\n")
    endforeach()
elseif (UNIX)
    string(APPEND tsubame_link "dylib=stdc++\ndylib=m\ndylib=pthread\ndylib=dl\n")
elseif (WIN32)
    # ggml's CPU backend reads the processor's name from the registry.
    string(APPEND tsubame_link "dylib=advapi32\n")
endif()
file(WRITE "${CMAKE_BINARY_DIR}/tsubame-link.txt" "${tsubame_link}")
