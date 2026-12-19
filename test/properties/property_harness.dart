import 'dart:async';
import 'dart:math' as math;

/// Failure raised when a property-based test finds a counterexample.
class PropertyFailure implements Exception {
  PropertyFailure({
    required this.property,
    this.bugId,
    required this.seed,
    required this.trial,
    required this.shrinkSteps,
    required this.original,
    required this.minimal,
    required this.error,
    this.stackTrace,
  });

  final String property;
  final String? bugId;
  final int seed;
  final int trial;
  final int shrinkSteps;
  final Object? original;
  final Object? minimal;
  final Object error;
  final StackTrace? stackTrace;

  @override
  String toString() {
    final tag = bugId == null ? '' : '[$bugId] ';
    final buf = StringBuffer()
      ..writeln('PropertyFailure: $tag$property')
      ..writeln('  seed=$seed, trial=$trial, shrinkSteps=$shrinkSteps')
      ..writeln('  minimal counterexample: $minimal')
      ..writeln('  original counterexample: $original')
      ..writeln('  error: $error');
    if (stackTrace != null) {
      buf.writeln(stackTrace);
    }
    return buf.toString();
  }
}

/// Deterministic seeded PRNG (Mulberry32) with zero external dependencies.
/// Produces identical sequences across runs and platforms for a given seed.
class PropertyRandom {
  PropertyRandom(int seed) : _state = seed & 0xFFFFFFFF;

  int _state;

  /// Returns a uniformly distributed 32-bit unsigned integer.
  int nextUint32() {
    _state = (_state + 0x6D2B79F5) & 0xFFFFFFFF;
    var t = _state;
    t = _mul32(t ^ (t >>> 15), t | 1);
    t ^= (t + _mul32(t ^ (t >>> 7), t | 61)) & 0xFFFFFFFF;
    return (t ^ (t >>> 14)) & 0xFFFFFFFF;
  }

  static int _mul32(int a, int b) {
    final aLo = a & 0xFFFF;
    final aHi = (a >>> 16) & 0xFFFF;
    final bLo = b & 0xFFFF;
    final bHi = (b >>> 16) & 0xFFFF;
    final lo = aLo * bLo;
    final mid = (aHi * bLo + aLo * bHi) & 0xFFFF;
    return (lo + (mid << 16)) & 0xFFFFFFFF;
  }

  /// Returns an integer in `[0, max)`.
  int nextInt(int max) {
    if (max <= 0) {
      throw ArgumentError.value(max, 'max', 'Must be positive');
    }
    if (max <= 0x100000000) {
      return nextUint32() % max;
    }
    final hi = nextUint32();
    final lo = nextUint32();
    final combined = ((hi & 0x1FFFFF) << 32) | lo;
    return combined % max;
  }

  /// Returns an integer in `[min, max]` inclusive.
  int range(int min, int max) {
    if (max < min) {
      throw ArgumentError('max ($max) must be >= min ($min)');
    }
    if (max == min) return min;
    final span = max - min + 1;
    if (span <= 0) {
      // Fallback for huge spans across 0.
      return nextBool() ? min : max;
    }
    return min + nextInt(span);
  }

  bool nextBool([double trueProbability = 0.5]) =>
      nextDouble() < trueProbability;

  /// Returns a double in `[0.0, 1.0)`.
  double nextDouble() => nextUint32() / 0x100000000;

  /// Picks one element uniformly from a non-empty list.
  T pick<T>(List<T> items) {
    if (items.isEmpty) {
      throw ArgumentError('Cannot pick from an empty list');
    }
    return items[nextInt(items.length)];
  }

  /// Returns a shuffled copy of [items].
  List<T> shuffle<T>(Iterable<T> items) {
    final copy = items.toList(growable: true);
    for (var i = copy.length - 1; i > 0; i--) {
      final j = nextInt(i + 1);
      final tmp = copy[i];
      copy[i] = copy[j];
      copy[j] = tmp;
    }
    return copy;
  }
}

/// Runs a synchronous universal property over [trials] seeded random inputs.
///
/// When a trial fails and [shrink] is supplied, performs greedy minimal
/// counterexample shrinking (up to [maxShrinks] accepted shrink steps) before
/// throwing [PropertyFailure].
void checkProperty<T>(
  String name, {
  String? bugId,
  int seed = 0x1A2B3C4D,
  int trials = 200,
  int maxSize = 60,
  int maxShrinks = 200,
  required T Function(PropertyRandom rng, int size) generate,
  Iterable<T> Function(T value)? shrink,
  String Function(T value)? format,
  required void Function(T value) property,
}) {
  assert(trials >= 1);
  final rng = PropertyRandom(seed);
  final show = format ?? (T v) => '$v';

  for (var trial = 0; trial < trials; trial++) {
    final size = trials == 1 ? maxSize : (trial * maxSize) ~/ (trials - 1);
    final input = generate(rng, size);
    try {
      property(input);
    } catch (error, stackTrace) {
      var minimal = input;
      var lastError = error;
      var lastStack = stackTrace;
      var steps = 0;
      if (shrink != null) {
        while (steps < maxShrinks) {
          var improved = false;
          for (final candidate in shrink(minimal)) {
            try {
              property(candidate);
            } catch (candidateError, candidateStack) {
              minimal = candidate;
              lastError = candidateError;
              lastStack = candidateStack;
              steps++;
              improved = true;
              break;
            }
          }
          if (!improved) break;
        }
      }
      throw PropertyFailure(
        property: name,
        bugId: bugId,
        seed: seed,
        trial: trial,
        shrinkSteps: steps,
        original: show(input),
        minimal: show(minimal),
        error: lastError,
        stackTrace: lastStack,
      );
    }
  }
}

/// Asynchronous counterpart to [checkProperty] for storage/widget/engine tests.
Future<void> checkPropertyAsync<T>(
  String name, {
  String? bugId,
  int seed = 0x1A2B3C4D,
  int trials = 120,
  int maxSize = 40,
  int maxShrinks = 120,
  required T Function(PropertyRandom rng, int size) generate,
  Iterable<T> Function(T value)? shrink,
  String Function(T value)? format,
  required FutureOr<void> Function(T value) property,
}) async {
  assert(trials >= 1);
  final rng = PropertyRandom(seed);
  final show = format ?? (T v) => '$v';

  for (var trial = 0; trial < trials; trial++) {
    final size = trials == 1 ? maxSize : (trial * maxSize) ~/ (trials - 1);
    final input = generate(rng, size);
    try {
      await property(input);
    } catch (error, stackTrace) {
      var minimal = input;
      var lastError = error;
      var lastStack = stackTrace;
      var steps = 0;
      if (shrink != null) {
        while (steps < maxShrinks) {
          var improved = false;
          for (final candidate in shrink(minimal)) {
            try {
              await property(candidate);
            } catch (candidateError, candidateStack) {
              minimal = candidate;
              lastError = candidateError;
              lastStack = candidateStack;
              steps++;
              improved = true;
              break;
            }
          }
          if (!improved) break;
        }
      }
      throw PropertyFailure(
        property: name,
        bugId: bugId,
        seed: seed,
        trial: trial,
        shrinkSteps: steps,
        original: show(input),
        minimal: show(minimal),
        error: lastError,
        stackTrace: lastStack,
      );
    }
  }
}

/// Composable shrinkers for primitive and collection types.
abstract final class Shrink {
  /// Shrinks an integer toward `0` using binary halving steps.
  static Iterable<int> intTowardZero(int value) sync* {
    if (value == 0) return;
    yield 0;
    var diff = value;
    while (diff != 0) {
      final half = diff ~/ 2;
      if (half == 0) break;
      final candidate = value - half;
      if (candidate != 0 && candidate != value) yield candidate;
      diff = half;
    }
    yield value > 0 ? value - 1 : value + 1;
  }

  /// Shrinks a list by removing chunks, removing single items, then shrinking
  /// individual elements via [shrinkItem].
  static Iterable<List<T>> list<T>(
    List<T> items, {
    Iterable<T> Function(T item)? shrinkItem,
    int minLength = 0,
  }) sync* {
    if (items.length <= minLength) {
      if (shrinkItem != null) {
        for (var i = 0; i < items.length; i++) {
          for (final shrunk in shrinkItem(items[i])) {
            final copy = List<T>.of(items);
            copy[i] = shrunk;
            yield copy;
          }
        }
      }
      return;
    }
    if (minLength == 0) yield <T>[];
    // Chunk removal (fast binary shrinking).
    var chunk = items.length ~/ 2;
    while (chunk >= 1) {
      for (var start = 0; start + chunk <= items.length; start += chunk) {
        if (items.length - chunk < minLength) break;
        final copy = List<T>.of(items)..removeRange(start, start + chunk);
        yield copy;
      }
      chunk ~/= 2;
    }
    // Single-element shrinking.
    if (shrinkItem != null) {
      for (var i = 0; i < items.length; i++) {
        for (final shrunk in shrinkItem(items[i])) {
          final copy = List<T>.of(items);
          copy[i] = shrunk;
          yield copy;
        }
      }
    }
  }

  /// Shrinks a string by truncation, chunk deletion, and single-rune removal.
  static Iterable<String> string(String value, {int minLength = 0}) sync* {
    if (value.isEmpty) return;
    final runes = value.runes.toList(growable: false);
    if (runes.length <= minLength) return;
    if (minLength == 0) yield '';
    var chunk = math.max(1, runes.length ~/ 2);
    while (chunk >= 1) {
      for (var start = 0; start + chunk <= runes.length; start += chunk) {
        if (runes.length - chunk < minLength) break;
        final next = <int>[
          ...runes.sublist(0, start),
          ...runes.sublist(start + chunk),
        ];
        yield String.fromCharCodes(next);
      }
      if (chunk == 1) break;
      chunk ~/= 2;
    }
  }
}

/// Reusable domain generators for Luna property tests.
abstract final class Gen {
  static const List<String> _emojiPool = <String>[
    '😀',
    '🥰',
    '👍',
    '❤️',
    '🎉',
    '🌸',
    '🙏',
    '✨',
    '😂',
    '🥹',
    '🫶',
    '🔥',
    '1️⃣',
    '#️⃣',
    '*️⃣',
    '👨‍👩‍👧‍👦',
    '👨🏿‍❤️‍💋‍👨🏿',
    '👍🏽',
    '☺️',
    '☺\uFE0E',
    '❤️\u200D🔥',
  ];

  static const List<String> _asciiPool = <String>[
    'a',
    'b',
    'Z',
    '0',
    ' ',
    '\t',
    '\n',
    '@',
    '＠',
    '!',
    '.',
    ',',
    '/',
    '_',
    '-',
    ':',
    ';',
    '*',
    '`',
    '[',
    ']',
    '(',
    ')',
    '<',
    '>',
  ];

  static const List<String> _cjkPool = <String>[
    '你',
    '好',
    '哈',
    '基',
    '米',
    '今',
    '天',
    '晚',
    '上',
    '休',
    '息',
    '啦',
    '表',
    '情',
    '包',
    '但',
    '是',
    '不',
    '过',
    '其',
    '实',
    '算',
    '了',
    '只',
    '是',
    '…',
    '。',
    '，',
    '！',
    '？',
  ];

  /// Generates rich Unicode strings mixing ASCII, CJK, whitespace, newlines,
  /// mentions, and ZWJ/skin-tone/VS15/VS16 emoji sequences.
  static String richString(PropertyRandom rng, int maxUnits) {
    final len = maxUnits <= 0 ? 0 : rng.nextInt(maxUnits + 1);
    final buf = StringBuffer();
    for (var i = 0; i < len; i++) {
      final roll = rng.nextDouble();
      if (roll < 0.45) {
        buf.write(rng.pick(_asciiPool));
      } else if (roll < 0.80) {
        buf.write(rng.pick(_cjkPool));
      } else {
        buf.write(rng.pick(_emojiPool));
      }
    }
    return buf.toString();
  }

  /// Generates emoji-only strings of 0..5 clusters (including VS15/ZWJ/keycap).
  static String emojiSequence(PropertyRandom rng, {int maxCount = 5}) {
    final count = rng.nextInt(maxCount + 1);
    final buf = StringBuffer();
    for (var i = 0; i < count; i++) {
      buf.write(rng.pick(_emojiPool));
    }
    return buf.toString();
  }

  /// Generates an arbitrary opaque ARGB color integer (`0xFF000000..0xFFFFFFFF`).
  static int opaqueArgb(PropertyRandom rng) => 0xFF000000 | rng.nextUint32();

  /// Generates an arbitrary ARGB color integer including non-opaque alpha.
  static int anyArgb(PropertyRandom rng) => rng.nextUint32();

  /// Generates a seed color integer where `0` represents "absent".
  static int optionalSeed(PropertyRandom rng) {
    if (rng.nextBool(0.3)) return 0;
    // Include edge colors (pure black/white/red/green/blue/gray) frequently.
    const edges = <int>[
      0xFF000000,
      0xFFFFFFFF,
      0xFFFF0000,
      0xFF00FF00,
      0xFF0000FF,
      0xFF808080,
      0xFFF973A8,
      0xFF57388B,
      0xFF0D0C0B,
      0xFFF4EBDD,
      0xFF123456,
    ];
    if (rng.nextBool(0.25)) return rng.pick(edges);
    return rng.nextUint32();
  }

  /// Generates timestamps spanning midnight, 20-minute separators, 60-second
  /// bubble-grouping boundaries, leap years, and multi-day gaps.
  static int timestampMs(PropertyRandom rng, {int? anchorMs}) {
    final base = anchorMs ?? DateTime(2026, 12, 19, 23, 55).millisecondsSinceEpoch;
    final roll = rng.nextDouble();
    if (roll < 0.25) {
      // Around +/- 2 minutes (group window = 60s).
      return base + rng.range(-120000, 120000);
    } else if (roll < 0.50) {
      // Around +/- 30 minutes (separator gap = 20m).
      return base + rng.range(-30 * 60000, 30 * 60000);
    } else if (roll < 0.75) {
      // Across midnight / +/- 2 days.
      return base + rng.range(-2 * 86400000, 2 * 86400000);
    } else if (roll < 0.90) {
      // Leap day / year boundary.
      final years = <int>[2024, 2025, 2026, 2027, 2030];
      final y = rng.pick(years);
      final m = rng.range(1, 12);
      final d = rng.range(1, 28);
      final h = rng.range(0, 23);
      final min = rng.range(0, 59);
      return DateTime(y, m, d, h, min).millisecondsSinceEpoch;
    }
    return base + rng.range(-365 * 86400000, 365 * 86400000);
  }

  /// Generates a short identifier suitable for card/conversation/message IDs.
  static String id(PropertyRandom rng, String prefix, int maxNum) =>
      '${prefix}_${rng.nextInt(math.max(1, maxNum))}';

  /// Generates a list of random length up to [maxLength].
  static List<T> list<T>(
    PropertyRandom rng,
    int maxLength,
    T Function(PropertyRandom rng, int index) item, {
    int minLength = 0,
  }) {
    final span = math.max(0, maxLength - minLength);
    final len = minLength + (span == 0 ? 0 : rng.nextInt(span + 1));
    return List<T>.generate(len, (i) => item(rng, i), growable: false);
  }
}
