# libsf_llm.so: llama.cpp (static, own ggml) behind the small sf_llm_* API.
cmake_minimum_required(VERSION 3.22)
project(sf_llm C CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

set(SF_THIRD_PARTY "${CMAKE_CURRENT_LIST_DIR}/../third_party" CACHE PATH "Engine sources")
set(SF_LLAMA_LABEL "unknown" CACHE STRING "llama.cpp version label")

# Static engine inside one shared library. No OpenMP (Android has no
# system libomp); ggml uses its own thread pool. No native -march: the
# library must run on every phone of the ABI.
set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(GGML_OPENMP OFF CACHE BOOL "" FORCE)
set(GGML_NATIVE OFF CACHE BOOL "" FORCE)
set(GGML_LLAMAFILE ON CACHE BOOL "" FORCE)
set(LLAMA_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_TOOLS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_SERVER OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_COMMON OFF CACHE BOOL "" FORCE)
set(LLAMA_CURL OFF CACHE BOOL "" FORCE)
set(LLAMA_OPENSSL OFF CACHE BOOL "" FORCE)
if(ANDROID)
    # One section per function and per data item, so the linker can drop
    # what nothing uses (--gc-sections below). Does not change the code.
    string(APPEND CMAKE_C_FLAGS " -ffunction-sections -fdata-sections")
    string(APPEND CMAKE_CXX_FLAGS " -ffunction-sections -fdata-sections")
endif()
add_subdirectory("${SF_THIRD_PARTY}/llama.cpp" llama EXCLUDE_FROM_ALL)

add_library(sf_llm SHARED sf_llm.cpp)
target_compile_definitions(sf_llm PRIVATE SF_LLAMA_LABEL="${SF_LLAMA_LABEL}")
target_link_libraries(sf_llm PRIVATE llama)
include("${CMAKE_CURRENT_LIST_DIR}/../common/fd_path.cmake")
sf_add_fd_path(sf_llm)
target_link_options(sf_llm PRIVATE
    "-Wl,--version-script=${CMAKE_CURRENT_LIST_DIR}/exports.map"
    "-Wl,--no-undefined")
if(ANDROID)
    target_link_libraries(sf_llm PRIVATE log)
    # Size without speed loss: drop code nothing calls (--gc-sections), fold identical functions
    # (--icf=safe) and merge equal strings (-O2). Compiler settings stay -O3.
    target_link_options(sf_llm PRIVATE "-Wl,-z,max-page-size=16384" "-static-libstdc++"
        "-Wl,--gc-sections" "-Wl,--icf=safe" "-Wl,-O2")
endif()
