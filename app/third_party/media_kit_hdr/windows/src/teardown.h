#ifndef MEDIA_KIT_HDR_TEARDOWN_H_
#define MEDIA_KIT_HDR_TEARDOWN_H_

#include <memory>
#include <optional>
#include <utility>
#include <vector>

// What MpvSurfacePlugin::Shutdown() does with the host windows once the
// worker has finished (or been abandoned), free of windows.h so it is unit
// tested on any host. |Host| needs only Show(bool); the plugin passes
// HostWindow.
//
// |cleared| is the shutdown detach's outcome: true when `current-vo` cleared,
// false when the detach timed out, nullopt when the worker never got there.
// Only a cleared output lets |current| be destroyed. Otherwise mpv may still
// render into it, so it joins |kept|. Every kept host is then hidden and
// released rather than destroyed: destroying a window mpv still uses would
// leave mpv drawing into a dead HWND, so they go with the process instead.
//
// Returns the released hosts, which nobody owns any more. The plugin ignores
// them; tests use them to check what was kept and to free their fakes.
template <typename Host>
std::vector<Host*> ReleaseHostsAtShutdown(
    std::optional<bool> cleared, std::unique_ptr<Host>& current,
    std::vector<std::unique_ptr<Host>>& kept) {
  if (cleared.value_or(false)) {
    current.reset();
  } else if (current) {
    kept.push_back(std::move(current));
  }
  std::vector<Host*> released;
  for (std::unique_ptr<Host>& host : kept) {
    host->Show(false);
    released.push_back(host.release());
  }
  kept.clear();
  return released;
}

#endif  // MEDIA_KIT_HDR_TEARDOWN_H_
