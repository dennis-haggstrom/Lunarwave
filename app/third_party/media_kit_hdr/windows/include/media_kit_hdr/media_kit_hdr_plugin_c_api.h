#ifndef FLUTTER_PLUGIN_MEDIA_KIT_HDR_PLUGIN_C_API_H_
#define FLUTTER_PLUGIN_MEDIA_KIT_HDR_PLUGIN_C_API_H_

#include <flutter_plugin_registrar.h>

#ifdef FLUTTER_PLUGIN_IMPL
#define FLUTTER_PLUGIN_EXPORT __declspec(dllexport)
#else
#define FLUTTER_PLUGIN_EXPORT __declspec(dllimport)
#endif

#if defined(__cplusplus)
extern "C" {
#endif

// Called by the app's generated plugin registrant. Registers the
// `media_kit_hdr/surface` channels and the top-level window-proc delegate;
// the app needs no runner code.
FLUTTER_PLUGIN_EXPORT void MediaKitHdrPluginCApiRegisterWithRegistrar(
    FlutterDesktopPluginRegistrarRef registrar);

#if defined(__cplusplus)
}  // extern "C"
#endif

#endif  // FLUTTER_PLUGIN_MEDIA_KIT_HDR_PLUGIN_C_API_H_
