#ifndef MEDIA_KIT_HDR_MPV_SURFACE_PLUGIN_H_
#define MEDIA_KIT_HDR_MPV_SURFACE_PLUGIN_H_

#include <flutter/encodable_value.h>
#include <flutter/event_channel.h>
#include <flutter/event_sink.h>
#include <flutter/method_call.h>
#include <flutter/method_channel.h>
#include <flutter/method_result.h>
#include <flutter/plugin_registrar_windows.h>
#include <windows.h>

#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <vector>

#include "attach_sequence.h"
#include "host_window.h"
#include "mpv_worker.h"
#include "mpv_writer.h"

namespace media_kit_hdr {

// Puts an mpv player's video output into a HostWindow behind the Flutter
// window on Windows, and takes it out: the Windows side of
// lib/src/surface_platform.dart, with the semantics of the Darwin
// MpvSurfacePlugin.swift.
//
// Method channel `media_kit_hdr/surface`:
// - `eligibility() -> {eligible: true}`: always eligible (see
//   HandleMethodCall).
// - `attach({handle, viewId, options}) -> null`: creates the host window,
//   turns on DWM blur-behind with an empty region over the owner so the
//   Flutter window's transparent pixels show what is behind it, shows the
//   host behind it, then writes `wid` (the host HWND as a decimal integer),
//   each `[name, value]` option in order, then `vid=auto`. The first refused
//   write stops the sequence and replies `attach-failed` naming it. The host
//   and the transparency stay: the Dart side always detaches after a failed
//   attach, and that detach cleans up. `viewId` is ignored: there is no
//   platform view on Windows. `host-failed` when the host window or the
//   transparency could not be set up.
// - `setOption({handle, name, value}) -> null`; a refused write is logged.
// - `awaitVideoOutput({handle}) -> {started, failed}`: polls for up to 2 s
//   (attach_sequence.h has the rules).
// - `detach({handle}) -> null`: writes `vid=no` and waits up to 3 s for
//   `current-vo` to clear, then destroys the host window and turns the
//   transparency off. When it does not clear, mpv may still render into the
//   host, so the host is hidden and kept for the life of the app (a hidden
//   HWND is still a valid mpv target), no longer following the owner, and
//   the transparency is turned off all the same. It is logged and the call
//   still succeeds, so closing a player never hangs. Only a detach for the
//   handle that owns the host touches the host and the transparency
//   (DetachMayTouchHost): one host is shared by successive attachments, so
//   a late detach for an earlier handle only writes its own `vid=no`.
// - `setRect` and `appliedTarget` are Linux calls: `null` here.
//
// Event channel `media_kit_hdr/surface/events`:
// `{edrHeadroom, potentialHeadroom, screenName}` for the monitor holding the
// owner window (display_info.h), sent on listen, on WM_DISPLAYCHANGE (which
// includes Windows HDR being toggled), on WM_DPICHANGED, and when WM_MOVE or
// WM_WINDOWPOSCHANGED lands the window on a different monitor.
//
// The owner: the Flutter top-level window, which the host sits behind and
// whose transparency the plugin toggles. Flutter's runner template registers
// plugins before it parents the view under the top-level window (the view
// still sits under HWND_MESSAGE then), so the owner is resolved lazily: from
// the first top-level message the window-proc delegate receives, or with
// GetAncestor(view, GA_ROOT) at the first method call, never at registration.
//
// Window messages: the plugin registers a top-level window-proc delegate
// (PluginRegistrarWindows::RegisterTopLevelWindowProcDelegate), which the
// template runner reaches through HandleTopLevelWindowProc. It keeps the
// host aligned with the owner (HandleOwnerMessage: move, size, z-order,
// topmost, minimize, show), sends display events, and runs Shutdown() on
// WM_DESTROY, before the runner's own OnDestroy tears the engine down. The
// delegate never consumes a message. No app code is needed.
//
// Threading: every mpv call runs on one MpvWorker thread, in arrival order,
// because they block (attach can block while mpv builds the output, and the
// polls block on purpose). Method channel results, the host window, DWM and
// the event sink belong to the platform thread: the worker hands each reply
// back through a queue drained when a message-only window the plugin owns
// receives its wake-up message. The plugin owns that window rather than
// posting to the owner so replies never depend on the owner being resolved
// or on another delegate's handling of top-level messages.
class MpvSurfacePlugin : public flutter::Plugin {
 public:
  // Creates the plugin and hands it to |registrar|, which keeps it alive.
  static void RegisterWithRegistrar(flutter::PluginRegistrarWindows* registrar);

  // Registers both channels and the window-proc delegate on |registrar|.
  explicit MpvSurfacePlugin(flutter::PluginRegistrarWindows* registrar);

  // Runs Shutdown() if it has not run, then unregisters the delegate and the
  // channels. Runs when the registrar goes, while the engine stops.
  ~MpvSurfacePlugin() override;

  MpvSurfacePlugin(const MpvSurfacePlugin&) = delete;
  MpvSurfacePlugin& operator=(const MpvSurfacePlugin&) = delete;

 private:
  class ReplyQueue;

  using MethodResult = flutter::MethodResult<flutter::EncodableValue>;

  // The reply window's procedure: drains the replies on its wake-up message.
  static LRESULT CALLBACK ReplyWndProc(HWND window, UINT message,
                                       WPARAM wparam, LPARAM lparam) noexcept;

  // The window-proc delegate: every top-level message, before the runner's
  // own handling. Never consumes one.
  std::optional<LRESULT> HandleTopLevelMessage(HWND hwnd, UINT message,
                                               WPARAM wparam, LPARAM lparam);

  // The owner, resolving it on first use. Null until the view has a
  // top-level ancestor.
  HWND Owner();

  void HandleMethodCall(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<MethodResult> result);

  void Attach(int64_t handle, std::vector<MpvOption> options,
              std::shared_ptr<MethodResult> result);
  void Detach(int64_t handle, std::shared_ptr<MethodResult> result);

  // Runs |work| on the worker; the function it returns then runs on the
  // platform thread. Replies "unavailable" once the plugin has shut down.
  void RunOnWorker(std::function<std::function<void()>(MpvWriter&)> work,
                   const std::shared_ptr<MethodResult>& result);

  // Runs every reply the worker handed back.
  void DrainReplies();

  // Detaches whatever is attached, synchronously and bounded: it waits up to
  // 3.5 s (the 3 s detach poll plus slack for the handoff) for the worker to
  // finish what is queued and clear the output. Then it runs pending replies,
  // destroys the host window if the output cleared and otherwise hides and
  // leaks it (ReleaseHostsAtShutdown, teardown.h), and stops the worker,
  // abandoning it if it is still busy so the app never hangs on close. Runs
  // on the owner's WM_DESTROY, before the Flutter engine is destroyed.
  // Idempotent.
  void Shutdown();

  // Turns DWM blur-behind with an empty region on (true) or off (false) for
  // the owner, so its alpha shows the host window behind it. Returns whether
  // DWM accepted the change (true when already in that state). Attach needs
  // it; a failed "off" still resets the flag and callers ignore the result.
  bool SetTransparent(bool transparent);

  // Sends the display event for the owner's current monitor.
  void ReportDisplay();

  flutter::PluginRegistrarWindows* registrar_;
  // Resolved by Owner() or the first top-level message.
  HWND owner_ = nullptr;
  std::optional<int> window_proc_delegate_;

  // The message-only window the worker's replies wake. Its GWLP_USERDATA
  // points at this plugin until Shutdown() destroys it.
  HWND reply_window_ = nullptr;

  std::shared_ptr<MpvWriter> writer_;
  std::shared_ptr<ReplyQueue> replies_;
  std::unique_ptr<MpvWorker> worker_;

  // The host of the current attachment, if any.
  std::unique_ptr<HostWindow> host_;
  // Hosts whose detach timed out, hidden: mpv may still render into them.
  std::vector<std::unique_ptr<HostWindow>> kept_hosts_;
  // Bumped by every attach, so a detach that completes after a newer attach
  // leaves the newer attachment's host alone.
  uint64_t generation_ = 0;
  // The handle of the current attachment, detached by Shutdown().
  std::optional<int64_t> attached_handle_;
  bool transparent_ = false;

  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> methods_;
  std::unique_ptr<flutter::EventChannel<flutter::EncodableValue>> display_;
  std::unique_ptr<flutter::EventSink<flutter::EncodableValue>> display_sink_;
  HMONITOR last_monitor_ = nullptr;
};

}  // namespace media_kit_hdr

#endif  // MEDIA_KIT_HDR_MPV_SURFACE_PLUGIN_H_
