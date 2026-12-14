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
add_subdirectory("${SF_THIRD_PARTY}/sd.cpp" sd EXCLUDE_FROM_ALL)

add_library(sf_image SHARED sf_image.cpp)
target_compile_definitions(sf_image PRIVATE SF_SD_LABEL="${SF_SD_LABEL}")
target_link_libraries(sf_image PRIVATE stable-diffusion)
target_link_options(sf_image PRIVATE
    "-Wl,--version-script=${CMAKE_CURRENT_LIST_DIR}/exports.map"
    "-Wl,--no-undefined")
if(ANDROID)
    target_link_libraries(sf_image PRIVATE log)
    target_link_options(sf_image PRIVATE "-Wl,-z,max-page-size=16384" "-static-libstdc++")
endif()
