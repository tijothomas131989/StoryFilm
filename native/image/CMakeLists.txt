# libsf_image.so: stable-diffusion.cpp (static, its own patched ggml) behind
# the small sf_image_* API.
cmake_minimum_required(VERSION 3.22)
project(sf_image C CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

set(SF_THIRD_PARTY "${CMAKE_CURRENT_LIST_DIR}/../third_party" CACHE PATH "Engine sources")
set(SF_SD_LABEL "unknown" CACHE STRING "stable-diffusion.cpp version label")

set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(GGML_OPENMP OFF CACHE BOOL "" FORCE)
set(GGML_NATIVE OFF CACHE BOOL "" FORCE)
set(SD_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(SD_BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(SD_OPENSSL OFF CACHE BOOL "" FORCE)
set(SD_WEBP OFF CACHE BOOL "" FORCE)
set(SD_WEBM OFF CACHE BOOL "" FORCE)
set(SD_BUILD_PCH OFF CACHE BOOL "" FORCE)
if(ANDROID)
    # One section per function and per data item, so the linker can drop
    # what nothing uses (--gc-sections below). Does not change the code.
    string(APPEND CMAKE_C_FLAGS " -ffunction-sections -fdata-sections")
    string(APPEND CMAKE_CXX_FLAGS " -ffunction-sections -fdata-sections")
endif()
add_subdirectory("${SF_THIRD_PARTY}/sd.cpp" sd EXCLUDE_FROM_ALL)

# Keep only the CLIP and Qwen word lists (about 26 MB smaller). See
# vocab_slim.cpp and docs/DECISIONS.md D18.
get_target_property(SF_SD_SOURCES stable-diffusion SOURCES)
list(LENGTH SF_SD_SOURCES SF_SD_COUNT_BEFORE)
list(FILTER SF_SD_SOURCES EXCLUDE REGEX "/tokenizers/vocab/vocab\\.cpp$")
list(LENGTH SF_SD_SOURCES SF_SD_COUNT_AFTER)
if(SF_SD_COUNT_BEFORE EQUAL SF_SD_COUNT_AFTER)
    message(FATAL_ERROR "stable-diffusion.cpp no longer has tokenizers/vocab/vocab.cpp: update vocab_slim.cpp")
endif()
list(APPEND SF_SD_SOURCES "${CMAKE_CURRENT_LIST_DIR}/vocab_slim.cpp")
set_property(TARGET stable-diffusion PROPERTY SOURCES ${SF_SD_SOURCES})

add_library(sf_image SHARED sf_image.cpp)
target_compile_definitions(sf_image PRIVATE SF_SD_LABEL="${SF_SD_LABEL}")
target_link_libraries(sf_image PRIVATE stable-diffusion)
include("${CMAKE_CURRENT_LIST_DIR}/../common/fd_path.cmake")
sf_add_fd_path(sf_image)
target_link_options(sf_image PRIVATE
    "-Wl,--version-script=${CMAKE_CURRENT_LIST_DIR}/exports.map"
    "-Wl,--no-undefined")
if(ANDROID)
    target_link_libraries(sf_image PRIVATE log)
    # Size without speed loss: drop code nothing calls (--gc-sections), fold identical functions
    # (--icf=safe) and merge equal strings (-O2). Compiler settings stay -O3.
    target_link_options(sf_image PRIVATE "-Wl,-z,max-page-size=16384" "-static-libstdc++"
        "-Wl,--gc-sections" "-Wl,--icf=safe" "-Wl,-O2")
endif()

# Word-list check for the build machine (ci/build-native.sh runs it).
if(NOT ANDROID)
    add_executable(sf_image_vocab_test vocab_test.cpp)
    target_include_directories(sf_image_vocab_test PRIVATE "${SF_THIRD_PARTY}/sd.cpp/src")
    target_link_libraries(sf_image_vocab_test PRIVATE stable-diffusion)
endif()
