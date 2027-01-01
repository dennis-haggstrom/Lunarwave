#include "include/media_kit_hdr/media_kit_hdr_plugin_c_api.h"

#include <flutter/plugin_registrar_windows.h>

#include "mpv_surface_plugin.h"

void MediaKitHdrPluginCApiRegisterWithRegistrar(
    FlutterDesktopPluginRegistrarRef registrar) {
  media_kit_hdr::MpvSurfacePlugin::RegisterWithRegistrar(
      flutter::PluginRegistrarManager::GetInstance()
          ->GetRegistrar<flutter::PluginRegistrarWindows>(registrar));
}
