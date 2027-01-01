#include "mpv_surface_plugin.h"

#include <dwmapi.h>
#include <flutter/event_stream_handler_functions.h>
#include <flutter/standard_method_codec.h>

#include <atomic>
#include <chrono>
#include <deque>
#include <mutex>
#include <string>
#include <utility>

#include "display_info.h"
#include "libmpv_writer.h"
#include "teardown.h"

namespace media_kit_hdr {

namespace {

using flutter::EncodableList;
using flutter::EncodableMap;
using flutter::EncodableValue;

constexpr const char kChannelName[] = "media_kit_hdr/surface";
constexpr const char kDisplayChannelName[] = "media_kit_hdr/surface/events";
constexpr const wchar_t kReplyMessageName[] = L"MediaKitHdrSurfaceReply";
constexpr const wchar_t kReplyWindowClassName[] = L"MEDIA_KIT_HDR_REPLY_WINDOW";

// How long Shutdown() waits for the worker: the detach poll plus slack for
// the handoff back.
constexpr std::chrono::milliseconds kShutdownWait(
    static_cast<int>(kDetachTimeoutSeconds * 1000) + 500);

void Log(const std::string& message) {
  OutputDebugStringA(("[media_kit_hdr] " + message + "\n").c_str());
}

const EncodableValue* Argument(const EncodableMap& args, const char* name) {
  auto it = args.find(EncodableValue(name));
  return it == args.end() ? nullptr : &it->second;
}

std::optional<int64_t> LongArgument(const EncodableMap& args,
                                    const char* name) {
  const EncodableValue* value = Argument(args, name);
  return value == nullptr ? std::nullopt : value->TryGetLongValue();
}

const std::string* StringArgument(const EncodableMap& args, const char* name) {
  const EncodableValue* value = Argument(args, name);
  return value == nullptr ? nullptr : std::get_if<std::string>(value);
}

// attach's `options`: a list of `[name, value]` string pairs. Absent is no
// options; anything malformed is nullopt.
std::optional<std::vector<MpvOption>> ParseOptions(const EncodableMap& args) {
  const EncodableValue* raw = Argument(args, "options");
  if (raw == nullptr || raw->IsNull()) {
    return std::vector<MpvOption>{};
  }
  const auto* list = std::get_if<EncodableList>(raw);
  if (list == nullptr) {
    return std::nullopt;
  }
  std::vector<MpvOption> options;
  for (const EncodableValue& entry : *list) {
    const auto* pair = std::get_if<EncodableList>(&entry);
    if (pair == nullptr || pair->size() != 2) {
      return std::nullopt;
    }
    const auto* name = std::get_if<std::string>(&(*pair)[0]);
    const auto* value = std::get_if<std::string>(&(*pair)[1]);
    if (name == nullptr || value == nullptr) {
      return std::nullopt;
    }
    options.emplace_back(*name, *value);
  }
  return options;
}

// Whether |hwnd| is a real top-level window: a child of the desktop. A view
// still parked under HWND_MESSAGE (before the runner's SetChildContent) has
// the message-only root as its parent instead.
bool IsTopLevelWindow(HWND hwnd) {
  return hwnd != nullptr && IsWindow(hwnd) &&
         GetAncestor(hwnd, GA_PARENT) == GetDesktopWindow();
}

// The message the reply window drains the replies on.
UINT ReplyMessage() {
  static const UINT message = RegisterWindowMessageW(kReplyMessageName);
  return message;
}

// Waits, bounded, for the worker to signal from Shutdown()'s last task.
//
// The wait keeps servicing messages other threads send to this one: mpv's
// output runs its own window thread, and tearing down its child of the host
// window sends messages to windows this thread owns. A plain blocking wait
// would stall that teardown until the bound runs out. Posted messages stay
// queued.
class Barrier {
 public:
  Barrier() : event_(CreateEventW(nullptr, TRUE, FALSE, nullptr)) {}
  ~Barrier() {
    if (event_ != nullptr) {
      CloseHandle(event_);
    }
  }

  Barrier(const Barrier&) = delete;
  Barrier& operator=(const Barrier&) = delete;

  void Signal(bool cleared) {
    cleared_.store(cleared ? kCleared : kNotCleared);
    if (event_ != nullptr) {
      SetEvent(event_);
    }
  }

  // Whether the output cleared, or nullopt if the worker did not get there
  // within |timeout|.
  std::optional<bool> WaitFor(std::chrono::milliseconds timeout) {
    using std::chrono::steady_clock;
    const steady_clock::time_point deadline = steady_clock::now() + timeout;
    while (event_ != nullptr) {
      auto remaining = std::chrono::duration_cast<std::chrono::milliseconds>(
          deadline - steady_clock::now());
      if (remaining.count() <= 0) {
        break;
      }
      DWORD status = MsgWaitForMultipleObjectsEx(
          1, &event_, static_cast<DWORD>(remaining.count()), QS_SENDMESSAGE,
          0);
      if (status == WAIT_OBJECT_0 + 1) {
        // Dispatches the sent messages; removes nothing from the queue.
        MSG msg;
        PeekMessageW(&msg, nullptr, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
        continue;
      }
      break;
    }
    switch (cleared_.load()) {
      case kCleared:
        return true;
      case kNotCleared:
        return false;
      default:
        return std::nullopt;
    }
  }

 private:
  static constexpr int kPending = 0;
  static constexpr int kCleared = 1;
  static constexpr int kNotCleared = 2;

  HANDLE event_;
  std::atomic<int> cleared_{kPending};
};

}  // namespace

// Hands work from the worker thread to the platform thread: Post queues it
// and wakes the reply window with the registered reply message, whose
// handler calls Take. Once closed, posted work is dropped and the window is
// never posted to again, so it can be destroyed.
class MpvSurfacePlugin::ReplyQueue {
 public:
  ReplyQueue(HWND window, UINT message) : window_(window), message_(message) {}

  // Any thread.
  void Post(std::function<void()> task) {
    std::lock_guard<std::mutex> lock(mutex_);
    if (closed_) {
      return;
    }
    tasks_.push_back(std::move(task));
    // Under the lock, so nothing posts once Close() has returned.
    PostMessageW(window_, message_, 0, 0);
  }

  // Platform thread.
  std::deque<std::function<void()>> Take() {
    std::lock_guard<std::mutex> lock(mutex_);
    std::deque<std::function<void()>> tasks;
    tasks.swap(tasks_);
    return tasks;
  }

  void Close() {
    std::deque<std::function<void()>> dropped;
    {
      std::lock_guard<std::mutex> lock(mutex_);
      closed_ = true;
      dropped.swap(tasks_);
    }
    // |dropped| is destroyed here, outside the lock.
  }

 private:
  const HWND window_;
  const UINT message_;
  std::mutex mutex_;
  std::deque<std::function<void()>> tasks_;
  bool closed_ = false;
};

// static
void MpvSurfacePlugin::RegisterWithRegistrar(
    flutter::PluginRegistrarWindows* registrar) {
  registrar->AddPlugin(std::make_unique<MpvSurfacePlugin>(registrar));
}

// static
LRESULT CALLBACK MpvSurfacePlugin::ReplyWndProc(HWND window, UINT message,
                                                WPARAM wparam,
                                                LPARAM lparam) noexcept {
  if (message == ReplyMessage()) {
    auto* plugin = reinterpret_cast<MpvSurfacePlugin*>(
        GetWindowLongPtrW(window, GWLP_USERDATA));
    if (plugin != nullptr) {
      plugin->DrainReplies();
    }
    return 0;
  }
  return DefWindowProcW(window, message, wparam, lparam);
}

MpvSurfacePlugin::MpvSurfacePlugin(flutter::PluginRegistrarWindows* registrar)
    : registrar_(registrar), writer_(std::make_shared<LibmpvWriter>()) {
  // The reply window: message-only, owned by the platform thread, which is
  // the thread registering plugins.
  WNDCLASSW window_class{};
  window_class.lpfnWndProc = ReplyWndProc;
  window_class.hInstance = PluginInstance();
  window_class.lpszClassName = kReplyWindowClassName;
  if (RegisterClassW(&window_class) != 0 ||
      GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
    reply_window_ = CreateWindowExW(0, kReplyWindowClassName, L"", 0, 0, 0, 0,
                                    0, HWND_MESSAGE, nullptr, PluginInstance(),
                                    nullptr);
  }
  if (reply_window_ != nullptr) {
    SetWindowLongPtrW(reply_window_, GWLP_USERDATA,
                      reinterpret_cast<LONG_PTR>(this));
    replies_ = std::make_shared<ReplyQueue>(reply_window_, ReplyMessage());
    worker_ = std::make_unique<MpvWorker>();
  } else {
    // No worker: every call that needs mpv replies "unavailable".
    Log("could not create the reply window; the surface is unavailable");
  }

  window_proc_delegate_ = registrar_->RegisterTopLevelWindowProcDelegate(
      [this](HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
        return HandleTopLevelMessage(hwnd, message, wparam, lparam);
      });

  methods_ = std::make_unique<flutter::MethodChannel<EncodableValue>>(
      registrar_->messenger(), kChannelName,
      &flutter::StandardMethodCodec::GetInstance());
  methods_->SetMethodCallHandler(
      [this](const flutter::MethodCall<EncodableValue>& call,
             std::unique_ptr<MethodResult> result) {
        HandleMethodCall(call, std::move(result));
      });

  display_ = std::make_unique<flutter::EventChannel<EncodableValue>>(
      registrar_->messenger(), kDisplayChannelName,
      &flutter::StandardMethodCodec::GetInstance());
  display_->SetStreamHandler(
      std::make_unique<flutter::StreamHandlerFunctions<EncodableValue>>(
          [this](const EncodableValue*,
                 std::unique_ptr<flutter::EventSink<EncodableValue>>&& events)
              -> std::unique_ptr<flutter::StreamHandlerError<EncodableValue>> {
            display_sink_ = std::move(events);
            ReportDisplay();
            return nullptr;
          },
          [this](const EncodableValue*)
              -> std::unique_ptr<flutter::StreamHandlerError<EncodableValue>> {
            display_sink_ = nullptr;
            return nullptr;
          }));
}

MpvSurfacePlugin::~MpvSurfacePlugin() {
  Shutdown();
  // PluginRegistrarWindows destroys its plugins first thing in its own
  // destructor, so the registrar and its messenger are still alive here.
  if (window_proc_delegate_.has_value()) {
    registrar_->UnregisterTopLevelWindowProcDelegate(*window_proc_delegate_);
  }
  methods_->SetMethodCallHandler(nullptr);
  display_->SetStreamHandler(nullptr);
  display_sink_ = nullptr;
}

HWND MpvSurfacePlugin::Owner() {
  if (owner_ == nullptr) {
    // Not at registration: the view sits under HWND_MESSAGE until the runner
    // parents it, and GA_ROOT would answer the view itself.
    flutter::FlutterView* view = registrar_->GetView();
    HWND view_hwnd = view == nullptr ? nullptr : view->GetNativeWindow();
    HWND root =
        view_hwnd == nullptr ? nullptr : GetAncestor(view_hwnd, GA_ROOT);
    if (IsTopLevelWindow(root)) {
      owner_ = root;
    }
  }
  return owner_;
}

std::optional<LRESULT> MpvSurfacePlugin::HandleTopLevelMessage(
    HWND hwnd, UINT message, WPARAM wparam, LPARAM /*lparam*/) {
  // The delegate only ever sees the runner's top-level window: the first
  // message resolves the owner without waiting for a method call.
  if (owner_ == nullptr && IsTopLevelWindow(hwnd)) {
    owner_ = hwnd;
  }

  if (message == WM_DESTROY) {
    // What the runner's OnDestroy did by hand: the engine is still alive
    // here (the runner handles WM_DESTROY after the delegates), so the
    // pending replies still reach Dart, and detaching mpv finishes before
    // the host window is destroyed.
    Shutdown();
    return std::nullopt;
  }

  // Only the current host follows the owner. Kept hosts stay hidden, so
  // they can never land above it.
  HandleOwnerMessage(host_.get(), hwnd, message, wparam);

  switch (message) {
    case WM_DISPLAYCHANGE:
    case WM_DPICHANGED:
      ReportDisplay();
      break;
    case WM_MOVE:
    case WM_WINDOWPOSCHANGED:
      if (display_sink_ &&
          MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) != last_monitor_) {
        ReportDisplay();
      }
      break;
  }
  return std::nullopt;
}

void MpvSurfacePlugin::HandleMethodCall(
    const flutter::MethodCall<EncodableValue>& call,
    std::unique_ptr<MethodResult> unique_result) {
  // Shared so worker tasks, which std::function must be able to copy, can
  // carry it.
  std::shared_ptr<MethodResult> result = std::move(unique_result);
  const std::string& method = call.method_name();

  // The calls that need no handle, or that only Linux implements.
  if (method == "eligibility") {
    // Always eligible. Windows 10 is the only OS requirement (DXGI 1.6 HDR
    // reporting and d3d11 gpu-next), and Flutter's own Windows floor is
    // already Windows 10, so the app could not be running otherwise. The
    // version is deliberately not checked with IsWindows10OrGreater: that
    // answers false for an app whose manifest lacks the Windows 10
    // compatibility GUID, and a plugin cannot supply the app's manifest.
    result->Success(EncodableValue(EncodableMap{
        {EncodableValue("eligible"), EncodableValue(true)},
    }));
    return;
  }
  if (method == "setRect" || method == "appliedTarget") {
    result->Success();
    return;
  }

  const auto* args = std::get_if<EncodableMap>(call.arguments());
  std::optional<int64_t> handle_arg =
      args == nullptr ? std::nullopt : LongArgument(*args, "handle");
  if (!handle_arg.has_value() || *handle_arg == 0) {
    result->Error("bad-args", method + ": missing handle");
    return;
  }

  if (method == "attach") {
    std::optional<std::vector<MpvOption>> options = ParseOptions(*args);
    if (!options.has_value()) {
      result->Error("bad-args", "attach: bad options");
      return;
    }
    Attach(*handle_arg, std::move(*options), result);
  } else if (method == "setOption") {
    const std::string* name_arg = StringArgument(*args, "name");
    const std::string* value_arg = StringArgument(*args, "value");
    if (name_arg == nullptr || value_arg == nullptr) {
      result->Error("bad-args", "setOption: name and value");
      return;
    }
    RunOnWorker(
        [handle = *handle_arg, name = *name_arg, value = *value_arg,
         result](MpvWriter& writer) -> std::function<void()> {
          int code = writer.SetProperty(handle, name, value);
          if (code != 0) {
            Log("set " + name + "=" + value + " failed: " +
                std::to_string(code));
          }
          return [result] { result->Success(); };
        },
        result);
  } else if (method == "awaitVideoOutput") {
    RunOnWorker(
        [handle = *handle_arg,
         result](MpvWriter& writer) -> std::function<void()> {
          SteadyPollClock clock;
          VideoOutputStart outcome = AwaitVideoOutput(writer, handle, clock);
          if (outcome == VideoOutputStart::kFailed) {
            Log("mpv deselected the video track: the video output failed");
          } else if (outcome == VideoOutputStart::kTimedOut) {
            Log("video output did not start within 2s");
          }
          return [result, outcome] {
            result->Success(EncodableValue(EncodableMap{
                {EncodableValue("started"),
                 EncodableValue(outcome == VideoOutputStart::kStarted)},
                {EncodableValue("failed"),
                 EncodableValue(outcome == VideoOutputStart::kFailed)},
            }));
          };
        },
        result);
  } else if (method == "detach") {
    Detach(*handle_arg, result);
  } else {
    result->NotImplemented();
  }
}

void MpvSurfacePlugin::Attach(int64_t handle, std::vector<MpvOption> options,
                              std::shared_ptr<MethodResult> result) {
  if (!worker_) {
    result->Error("unavailable", "attach: the mpv surface has shut down");
    return;
  }
  HWND owner = Owner();
  if (owner == nullptr) {
    // The view has no top-level window yet. Not `attach-failed`: nothing
    // about this libmpv is known.
    result->Error("host-failed", "attach: no top-level Flutter window");
    return;
  }
  // A re-attach (another handle, or the same one again) reuses the current
  // host: the previous handle's output is the caller's to detach first.
  if (!host_) {
    host_ = HostWindow::Create(owner);
    if (!host_) {
      // Not `attach-failed`: that code means mpv refused a write, which Dart
      // records against the app version. A window that could not be created
      // says nothing about this libmpv.
      result->Error("host-failed", "attach: could not create the host window");
      return;
    }
  }
  if (!SetTransparent(true)) {
    // Without transparency the opaque owner hides the video, so the attach
    // would succeed and show nothing. Undo what this call created (a host
    // that another attachment still owns stays) and let Dart fall back to the
    // texture path. `host-failed` is not a refusal: it says nothing about
    // this libmpv, so Dart does not record it.
    if (!attached_handle_) {
      host_.reset();
    }
    result->Error("host-failed",
                  "attach: could not make the Flutter window transparent");
    return;
  }
  // Aligns the host behind the owner and shows it.
  host_->Show(true);
  ++generation_;
  attached_handle_ = handle;

  const std::string wid =
      std::to_string(reinterpret_cast<intptr_t>(host_->hwnd()));
  RunOnWorker(
      [handle, wid, options = std::move(options),
       result](MpvWriter& writer) -> std::function<void()> {
        MpvWriteResult written = AttachToHost(writer, handle, wid, options);
        if (!written.ok) {
          Log(written.message);
        }
        return [result, written] {
          if (written.ok) {
            result->Success();
          } else {
            result->Error("attach-failed", written.message);
          }
        };
      },
      result);
}

void MpvSurfacePlugin::Detach(int64_t handle,
                              std::shared_ptr<MethodResult> result) {
  // The host is shared by successive attachments: a detach for a handle that
  // no longer owns it (another attach came first) only takes its own output
  // out.
  const bool owns_host = attached_handle_ == handle;
  if (owns_host) {
    attached_handle_.reset();
  }
  const uint64_t generation = generation_;
  RunOnWorker(
      [this, handle, owns_host, generation,
       result](MpvWriter& writer) -> std::function<void()> {
        SteadyPollClock clock;
        bool cleared = DetachFromHost(writer, handle, clock);
        if (!cleared) {
          Log("detach timed out after 3s waiting for current-vo to clear");
        }
        // Runs on the platform thread, only while the plugin is alive: the
        // reply queue is drained by the plugin and closed in Shutdown().
        return [this, owns_host, generation, cleared, result] {
          if (DetachMayTouchHost(owns_host, generation, generation_)) {
            if (cleared) {
              host_.reset();
            } else if (host_) {
              // mpv may still render into it, so the window lives on, hidden
              // (a hidden HWND is still a valid target) and no longer
              // following the owner.
              Log("keeping the host window for good, hidden: mpv may still "
                  "render into it");
              host_->Show(false);
              kept_hosts_.push_back(std::move(host_));
            }
            static_cast<void>(SetTransparent(false));
          }
          result->Success();
        };
      },
      result);
}

void MpvSurfacePlugin::RunOnWorker(
    std::function<std::function<void()>(MpvWriter&)> work,
    const std::shared_ptr<MethodResult>& result) {
  std::shared_ptr<MpvWriter> writer = writer_;
  std::shared_ptr<ReplyQueue> replies = replies_;
  // The task holds only what it co-owns, so an abandoned worker can finish it
  // after the plugin is gone.
  bool posted =
      worker_ && worker_->Post([work = std::move(work), writer, replies] {
        replies->Post(work(*writer));
      });
  if (!posted) {
    result->Error("unavailable", "the mpv surface has shut down");
  }
}

void MpvSurfacePlugin::DrainReplies() {
  if (!replies_) {
    return;
  }
  for (std::function<void()>& reply : replies_->Take()) {
    reply();
  }
}

void MpvSurfacePlugin::Shutdown() {
  if (!worker_) {
    return;
  }
  std::optional<int64_t> handle = attached_handle_;
  attached_handle_.reset();

  // Queued behind everything Dart already asked for, including a detach in
  // flight, then detaches what is still attached.
  auto barrier = std::make_shared<Barrier>();
  std::shared_ptr<MpvWriter> writer = writer_;
  bool posted = worker_->Post([writer, handle, barrier] {
    bool cleared = true;
    if (handle.has_value()) {
      SteadyPollClock clock;
      cleared = DetachFromHost(*writer, *handle, clock);
    }
    barrier->Signal(cleared);
  });
  std::optional<bool> cleared =
      posted ? barrier->WaitFor(kShutdownWait) : std::nullopt;

  if (cleared.has_value()) {
    worker_.reset();
    // The replies to what ran before the barrier, a detach among them, still
    // apply: the engine is alive until the owner finishes WM_DESTROY.
    DrainReplies();
  } else {
    Log("shutdown: the worker did not finish within the bound; abandoning it");
    worker_->Abandon();
    worker_.reset();
  }
  replies_->Close();
  if (reply_window_ != nullptr) {
    SetWindowLongPtrW(reply_window_, GWLP_USERDATA, 0);
    DestroyWindow(reply_window_);
    reply_window_ = nullptr;
  }

  // mpv may still render into a host whose output did not clear: those are
  // hidden and go with the process rather than destroy a window it uses.
  static_cast<void>(
      ReleaseHostsAtShutdown<HostWindow>(cleared, host_, kept_hosts_));
}

bool MpvSurfacePlugin::SetTransparent(bool transparent) {
  if (transparent_ == transparent) {
    return true;
  }
  HWND owner = Owner();
  if (owner == nullptr) {
    return !transparent;
  }
  // Blur-behind with an empty region makes DWM honour the alpha Flutter
  // renders, without any blur. DwmExtendFrameIntoClientArea is not enough:
  // since Windows 8 the extended frame is opaque, so transparent pixels show
  // the caption color (white in light mode), never the host window behind.
  // This is the same trick GLFW uses for transparent framebuffers.
  DWM_BLURBEHIND blur = {};
  blur.dwFlags = DWM_BB_ENABLE | DWM_BB_BLURREGION;
  blur.fEnable = transparent ? TRUE : FALSE;
  HRGN region = transparent ? CreateRectRgn(0, 0, -1, -1) : nullptr;
  blur.hRgnBlur = region;
  const HRESULT result = DwmEnableBlurBehindWindow(owner, &blur);
  if (region) {
    DeleteObject(region);
  }
  if (FAILED(result)) {
    Log(std::string("DwmEnableBlurBehindWindow failed to turn transparency ") +
        (transparent ? "on" : "off"));
  }
  // A failed "on" stays off, so the next attach tries again. A failed "off"
  // still counts as off: the window may stay see-through, but the next
  // attach then asks for "on" again instead of finding it already on, and
  // every detach after it tries "off" again.
  if (SUCCEEDED(result) || !transparent) {
    transparent_ = transparent;
  }
  return SUCCEEDED(result);
}

void MpvSurfacePlugin::ReportDisplay() {
  if (!display_sink_) {
    return;
  }
  HWND owner = Owner();
  // Before the owner is known (a listener that arrives first), the primary
  // monitor stands in; the first move or display change corrects it.
  last_monitor_ =
      owner != nullptr
          ? MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST)
          : MonitorFromPoint(POINT{0, 0}, MONITOR_DEFAULTTOPRIMARY);
  DisplayInfo info = ReadDisplayInfo(last_monitor_);
  display_sink_->Success(EncodableValue(EncodableMap{
      {EncodableValue("edrHeadroom"), EncodableValue(info.edr_headroom)},
      {EncodableValue("potentialHeadroom"),
       EncodableValue(info.potential_headroom)},
      {EncodableValue("screenName"), EncodableValue(info.screen_name)},
  }));
}

}  // namespace media_kit_hdr
