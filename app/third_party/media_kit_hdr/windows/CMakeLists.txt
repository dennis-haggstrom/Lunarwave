# The Flutter tooling requires that developers have a version of Visual Studio
# installed that includes CMake 3.14 or later. You should not increase this
# version, as doing so will cause the plugin to fail to compile for some
# customers of the plugin.
cmake_minimum_required(VERSION 3.14)

# Project-level configuration.
set(PROJECT_NAME "media_kit_hdr")
project(${PROJECT_NAME} LANGUAGES CXX)

# Explicitly opt in to modern CMake behaviors to avoid warnings with recent
# versions of CMake.
cmake_policy(VERSION 3.14...3.25)

# This value is used when generating builds using this plugin, so it must
# not be changed.
set(PLUGIN_NAME "media_kit_hdr_plugin")

# The surface plugin. libmpv is not linked: libmpv_writer.cpp resolves its
# symbols at runtime from the libmpv-2.dll the media_kit libs package ships.
list(APPEND PLUGIN_SOURCES
  "src/attach_sequence.cpp"
  "src/attach_sequence.h"
  "src/display_headroom.cpp"
  "src/display_headroom.h"
  "src/display_info.cpp"
  "src/display_info.h"
  "src/host_geometry.cpp"
  "src/host_geometry.h"
  "src/host_window.cpp"
  "src/host_window.h"
  "src/libmpv_writer.cpp"
  "src/libmpv_writer.h"
  "src/mpv_surface_plugin.cpp"
  "src/mpv_surface_plugin.h"
  "src/mpv_worker.cpp"
  "src/mpv_worker.h"
  "src/mpv_writer.h"
  "src/teardown.h"
)

# Define the plugin library target. Its name must not be changed (see comment
# on PLUGIN_NAME above).
add_library(${PLUGIN_NAME} SHARED
  "include/media_kit_hdr/media_kit_hdr_plugin_c_api.h"
  "media_kit_hdr_plugin_c_api.cpp"
  ${PLUGIN_SOURCES}
)

# Apply a standard set of build settings that are configured in the
# application-level CMakeLists.txt. This can be removed for plugins that want
# full control over build settings.
apply_standard_settings(${PLUGIN_NAME})

# Symbols are hidden by default to reduce the chance of accidental conflicts
# between plugins. This should not be removed; any symbols that should be
# exported should be explicitly exported with the FLUTTER_PLUGIN_EXPORT macro.
set_target_properties(${PLUGIN_NAME} PROPERTIES
  CXX_VISIBILITY_PRESET hidden)
target_compile_definitions(${PLUGIN_NAME} PRIVATE FLUTTER_PLUGIN_IMPL
  NOMINMAX UNICODE _UNICODE)

target_include_directories(${PLUGIN_NAME} INTERFACE
  "${CMAKE_CURRENT_SOURCE_DIR}/include")
target_include_directories(${PLUGIN_NAME} PRIVATE
  "${CMAKE_CURRENT_SOURCE_DIR}/src")
target_link_libraries(${PLUGIN_NAME} PRIVATE flutter flutter_wrapper_plugin
  dwmapi dxgi)

# Nothing to bundle: libmpv comes from the media_kit libs package.
set(media_kit_hdr_bundled_libraries
  ""
  PARENT_SCOPE
)
