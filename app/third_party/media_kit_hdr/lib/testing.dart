/// For tests only: the seam behind [HdrVideoController], so an app's widget
/// tests can run without the native plugin.
///
/// Implement [HdrSurfacePlatform] with a fake and pass it as the
/// `platform:` argument of the `HdrVideoController` constructor. The types
/// its methods use ([HdrOutputStart], [HdrEligibility], [HdrAppliedTarget],
/// [HdrDisplayInfo]) come from `package:media_kit_hdr/media_kit_hdr.dart`.
/// Nothing here is for production code, and its shape may change in any
/// release.
library;

export 'src/surface_platform.dart' show HdrSurfacePlatform;
