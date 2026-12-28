import 'dart:async';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/moments_screen.dart';

void main() {
  test('MomentPhotoCache caches stable MemoryImage, dedups in-flight, and evicts LRU', () async {
    var calls = 0;
    final completers = <int, Completer<Uint8List>>{};
    final cache = MomentPhotoCache(
      maxEntries: 2,
      maxBytes: 10,
      loader: (id) {
        calls++;
        return completers.putIfAbsent(id, Completer<Uint8List>.new).future;
      },
    );

    // Deduplicates concurrent reads for the same post id.
    final f1 = cache.load(1);
    final f2 = cache.load(1);
    expect(calls, 1);
    completers[1]!.complete(Uint8List.fromList([1, 2, 3, 4]));
    final img1a = await f1;
    final img1b = await f2;
    expect(identical(img1a, img1b), isTrue);

    // Subsequent loads return the exact same cached MemoryImage without hitting loader.
    final img1c = await cache.load(1);
    expect(identical(img1c, img1a), isTrue);
    expect(calls, 1);

    // Loading id 2 fits within maxEntries=2 & maxBytes=10 (4 + 4 = 8).
    final f3 = cache.load(2);
    completers[2]!.complete(Uint8List.fromList([5, 6, 7, 8]));
    await f3;
    expect(cache.length, 2);

    // Touching id 1 refreshes its recency; adding id 3 evicts id 2 (LRU).
    expect(identical(cache.peek(1), img1a), isTrue);
    final f4 = cache.load(3);
    completers[3]!.complete(Uint8List.fromList([9, 10, 11, 12]));
    await f4;
    expect(cache.length, 2);
    expect(cache.peek(1), isNotNull);
    expect(cache.peek(2), isNull);
    expect(cache.peek(3), isNotNull);

    // Explicit eviction and clear drop cached entries cleanly.
    cache.evict(1);
    expect(cache.peek(1), isNull);
    expect(cache.length, 1);
    cache.clear();
    expect(cache.length, 0);
  });
}
