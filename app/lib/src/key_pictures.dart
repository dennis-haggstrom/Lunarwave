/// The last key picture at or before [at], or null when there is none.
double? keyPictureBefore(List<double> keys, double at) {
  double? best;
  for (final k in keys) {
    if (k > at + 0.001) break;
    best = k;
  }
  return best;
}

/// The key picture nearest to [at], or null when there is none.
double? nearestKeyPicture(List<double> keys, double at) {
  double? best;
  for (final k in keys) {
    if (best != null && (k - at).abs() > (best - at).abs()) break;
    best = k;
  }
  return best;
}

/// The key picture (from [keys], in order) a jump from [from] to [to] should
/// land on, or null when none is close enough: then it's worth decoding up
/// to the exact spot.
///
/// A long jump may land 6 seconds off, a short one about half its length,
/// and it always moves a fair bit the way it was asked to.
double? nearKeyPicture(List<double> keys, {required double from, required double to}) {
  if (keys.isEmpty) return null;
  var lo = 0, hi = keys.length;
  while (lo < hi) {
    final mid = (lo + hi) >> 1;
    keys[mid] <= to ? lo = mid + 1 : hi = mid;
  }
  final by = to - from;
  final slack = by.abs() >= 25 ? 6.0 : by.abs() * 0.55;
  double? best;
  for (final i in [lo - 1, lo]) {
    if (i < 0 || i >= keys.length) continue;
    final k = keys[i];
    if ((k - to).abs() > slack || (k - from) * by.sign < by.abs() * 0.4) continue;
    if (best == null || (k - to).abs() < (best - to).abs()) best = k;
  }
  return best;
}
