# Adds sf_fd_path.c to an engine library. On Android the engines' file
# calls go through it (see that file), so they can read picked model files
# in place. `target` is sf_llm or sf_image.
function(sf_add_fd_path target)
    target_sources(${target} PRIVATE "${CMAKE_CURRENT_FUNCTION_LIST_DIR}/sf_fd_path.c")
    target_include_directories(${target} PRIVATE "${CMAKE_CURRENT_FUNCTION_LIST_DIR}")
    if(ANDROID)
        target_link_options(${target} PRIVATE
            "-Wl,--wrap=fopen" "-Wl,--wrap=open" "-Wl,--wrap=__open_2"
            "-Wl,--wrap=stat" "-Wl,--wrap=fileno")
    endif()
endfunction()
