/// Whether this machine can host the HDR surface.
library;

import 'package:flutter/foundation.dart'
    show
        TargetPlatform,
        debugPrint,
        defaultTargetPlatform,
        immutable,
        internal,
        kIsWeb,
        visibleForTesting;

import 'surface_platform.dart';

/// Why a machine cannot host the surface.
enum HdrIneligibleReason {
  /// Web or Android: the plugin has no implementation there.
  unsupportedPlatform,

  /// iOS below 16. Only iOS sends this.
  osTooOld,

  /// Linux on X11 or XWayland.
  notWayland,

  /// Linux: the compositor has no `wp_color_management_v1` with PQ and
  /// BT.2020.
  noColorManagement,

  /// Linux: EGL cannot create a 10-bit surface.
  no10BitEgl,

  /// Linux: the bundled libmpv lacks the gpu-next render API.
  rendererUnavailable;

  /// The reason named [name] (as the plugin sends it), or null when unknown.
  static HdrIneligibleReason? parse(Object? name) {
    for (final reason in values) {
      if (reason.name == name) return reason;
    }
    return null;
  }
}

/// The answer to [hdrSurfaceEligibility].
@immutable
class HdrEligibility {
  /// Creates an answer.
  const HdrEligibility({required this.eligible, this.reason});

  /// Whether the surface can run here.
  final bool eligible;

  /// Why not, when [eligible] is false and the plugin said.
  final HdrIneligibleReason? reason;

  /// The answer for a missing or failing plugin.
  static const unsupported = HdrEligibility(
    eligible: false,
    reason: HdrIneligibleReason.unsupportedPlatform,
  );

  /// Parses the plugin's `{eligible: bool, reason: String?}` reply. Not for
  /// apps.
  ///
  /// Throws a [FormatException] on a reply that does not fit, including a
  /// reason name this version does not know.
  @internal
  static HdrEligibility fromMap(Map<Object?, Object?> map) {
    final eligible = map['eligible'];
    if (eligible is! bool) {
      throw FormatException('eligibility reply without eligible: $map');
    }
    final name = map['reason'];
    final reason = name == null ? null : HdrIneligibleReason.parse(name);
    if (name != null && reason == null) {
      throw FormatException('unknown eligibility reason: $name');
    }
    return HdrEligibility(eligible: eligible, reason: reason);
  }

  @override
  bool operator ==(Object other) =>
      other is HdrEligibility &&
      other.eligible == eligible &&
      other.reason == reason;

  @override
  int get hashCode => Object.hash(eligible, reason);

  @override
  String toString() => 'HdrEligibility($eligible, $reason)';
}

Future<HdrEligibility>? _cached;

/// Whether this machine can host the surface.
///
/// On macOS, iOS and Windows it answers from the platform and OS version
/// alone. On Linux the plugin probes once (Wayland, colour management,
/// 10-bit EGL, and a throwaway render context with the gpu-next renderer).
/// The first answer is kept for the life of the process.
///
/// Never throws: a missing or failing plugin, or a reply this version cannot
/// read, answers not eligible with [HdrIneligibleReason.unsupportedPlatform].
Future<HdrEligibility> hdrSurfaceEligibility() => _cached ??= _probe();

Future<HdrEligibility> _probe() async {
  if (kIsWeb ||
      defaultTargetPlatform == TargetPlatform.android ||
      defaultTargetPlatform == TargetPlatform.fuchsia) {
    return HdrEligibility.unsupported;
  }
  try {
    return await const HdrSurfaceChannel().eligibility();
  } catch (e) {
    debugPrint('[media_kit_hdr] eligibility probe failed: $e');
    return HdrEligibility.unsupported;
  }
}

/// Forgets the cached answer of [hdrSurfaceEligibility].
@visibleForTesting
void resetHdrSurfaceEligibilityCache() => _cached = null;
