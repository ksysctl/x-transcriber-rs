# Wrapper around the vendored whisper.cpp, so its sources stay untouched.
cmake_minimum_required(VERSION 3.14)
project(xt_engine C CXX)

set(CMAKE_ARCHIVE_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/xtlib")
add_subdirectory("${WHISPER_SRC}" whisper.cpp EXCLUDE_FROM_ALL)

set(XT_LIBS whisper parakeet ggml ggml-cpu ggml-base)
# MinGW builds would otherwise drop the "lib" prefix from the ggml archives.
set_target_properties(${XT_LIBS} PROPERTIES PREFIX "lib" SUFFIX ".a")

# The encoder runs through a ggml scheduler that whisper.cpp gives no abort
# callback. Routing backend creation through the shim lets it keep a handle on
# the CPU backend and cancel in the middle of a graph.
foreach(target whisper parakeet)
    target_compile_definitions(${target} PRIVATE ggml_backend_init_by_type=xt_backend_init_by_type)
endforeach()

add_custom_target(xt_all DEPENDS ${XT_LIBS})
