import 'dart:math' as math;
import 'dart:typed_data';

/// Resizes the indexed frame rectangles and leaves each palette, loop setting,
/// and frame delay intact. Flutter's animated codec otherwise uses native pixels.
Uint8List resizeGifForCover(Uint8List bytes, int width, int height) {
  if (!needsGifResize(bytes, width, height)) return bytes;

  final sourceWidth = _u16(bytes, 6);
  final sourceHeight = _u16(bytes, 8);
  final scale = math.max(width / sourceWidth, height / sourceHeight);
  final targetWidth = (sourceWidth * scale).ceil();
  final targetHeight = (sourceHeight * scale).ceil();
  final input = _GifCursor(bytes)..position = 13;
  final result = BytesBuilder(copy: false)
    ..add(Uint8List.sublistView(bytes, 0, 6))
    ..add(_word(targetWidth))
    ..add(_word(targetHeight))
    ..add(Uint8List.sublistView(bytes, 10, 13));
  if (bytes[10] & 0x80 != 0) {
    result.add(input.take(_paletteBytes(bytes[10])));
  }

  Uint8List? control;
  while (input.position < bytes.length) {
    final start = input.position;
    switch (input.byte()) {
      case 0x3b:
        result.addByte(0x3b);
        return result.takeBytes();
      case 0x21:
        final extension = input.byte();
        input.subblocks();
        final span = Uint8List.sublistView(bytes, start, input.position);
        if (extension == 0xf9) {
          control = span;
        } else {
          if (extension == 0x01 && control != null) {
            result.add(control);
            control = null;
          }
          result.add(span);
        }
      case 0x2c:
        final left = input.word();
        final top = input.word();
        final frameWidth = input.word();
        final frameHeight = input.word();
        final flags = input.byte();
        final palette = flags & 0x80 != 0
            ? input.take(_paletteBytes(flags))
            : null;
        final minimum = input.byte();
        final raster = input.subblocks(copy: true);
        if (frameWidth == 0 || frameHeight == 0 || minimum < 2 || minimum > 8) {
          throw const FormatException('Invalid GIF frame.');
        }

        final x = _scaledEdge(left, targetWidth, sourceWidth);
        final y = _scaledEdge(top, targetHeight, sourceHeight);
        final right = _scaledEdge(
          math.min(left + frameWidth, sourceWidth),
          targetWidth,
          sourceWidth,
        );
        final bottom = _scaledEdge(
          math.min(top + frameHeight, sourceHeight),
          targetHeight,
          sourceHeight,
        );
        if (right <= x || bottom <= y) {
          // This patch covers zero sampled pixels. A transparent no-op frame
          // preserves its delay and position in the animation.
          final delay = control != null && control.length == 8
              ? Uint8List.sublistView(control, 4, 6)
              : Uint8List(2);
          result
            ..add([0x21, 0xf9, 4, 5])
            ..add(delay)
            ..add([0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0x80])
            ..add([0, 0, 0, 0, 0, 0])
            ..add([2, 2, 0x44, 0x01, 0]);
        } else {
          if (control != null) result.add(control);
          result
            ..addByte(0x2c)
            ..add(_word(x))
            ..add(_word(y))
            ..add(_word(right - x))
            ..add(_word(bottom - y))
            ..addByte(flags & ~0x40);
          if (palette != null) result.add(palette);
          final indices = _sample(
            raster,
            minimum,
            frameWidth: frameWidth,
            frameHeight: frameHeight,
            interlaced: flags & 0x40 != 0,
            columns: [
              for (var px = x; px < right; px++)
                px * sourceWidth ~/ targetWidth - left,
            ],
            rows: [
              for (var py = y; py < bottom; py++)
                py * sourceHeight ~/ targetHeight - top,
            ],
          );
          _encodeRaster(result, minimum, indices);
        }
        control = null;
      default:
        throw const FormatException('Invalid GIF block.');
    }
  }
  throw const FormatException('Incomplete GIF.');
}

bool needsGifResize(Uint8List bytes, int width, int height) =>
    bytes.length >= 13 &&
    bytes[0] == 0x47 &&
    bytes[1] == 0x49 &&
    bytes[2] == 0x46 &&
    _u16(bytes, 6) > width &&
    _u16(bytes, 8) > height;

int _scaledEdge(int edge, int target, int source) =>
    (edge * target + source - 1) ~/ source;

int _u16(Uint8List bytes, int at) => bytes[at] | bytes[at + 1] << 8;
List<int> _word(int number) => [number & 255, number >> 8];
int _paletteBytes(int flags) => 3 * (2 << (flags & 7));

class _GifCursor {
  _GifCursor(this.bytes);

  final Uint8List bytes;
  int position = 0;

  Uint8List take(int count) {
    final end = position + count;
    if (end > bytes.length) throw const FormatException('Truncated GIF data.');
    final data = Uint8List.sublistView(bytes, position, end);
    position = end;
    return data;
  }

  int byte() => take(1).single;
  int word() => _u16(take(2), 0);

  Uint8List subblocks({bool copy = false}) {
    final payload = BytesBuilder(copy: false);
    var count = byte();
    while (count > 0) {
      final data = take(count);
      if (copy) payload.add(data);
      count = byte();
    }
    return payload.takeBytes();
  }
}

Uint8List _sample(
  Uint8List data,
  int minimum, {
  required int frameWidth,
  required int frameHeight,
  required bool interlaced,
  required List<int> columns,
  required List<int> rows,
}) {
  int encodedRow(int row) {
    if (!interlaced || row % 8 == 0) return interlaced ? row ~/ 8 : row;
    final firstPass = (frameHeight + 7) ~/ 8;
    if (row % 8 == 4) return firstPass + row ~/ 8;
    final secondPass = (frameHeight + 3) ~/ 8;
    if (row % 4 == 2) return firstPass + secondPass + row ~/ 4;
    final thirdPass = (frameHeight + 1) ~/ 4;
    return firstPass + secondPass + thirdPass + row ~/ 2;
  }

  final sourceRows = <(int offset, int target)>[
    for (final (i, row) in rows.indexed) (encodedRow(row) * frameWidth, i),
  ]..sort((left, right) => left.$1.compareTo(right.$1));
  final output = Uint8List(columns.length * rows.length);
  final clear = 1 << minimum;
  final end = clear + 1;
  final prefixes = Uint16List(4096);
  final tails = Uint8List(4096);
  final firstColors = Uint8List(4096);
  final lengths = Uint16List(4096);
  final stack = Uint8List(4096);
  var width = minimum + 1;
  var next = end + 1;
  var previous = -1;
  var first = 0;
  var bit = 0;
  var seen = 0;
  var sampleRow = 0;
  var sampleColumn = 0;

  int samplePosition() => sourceRows[sampleRow].$1 + columns[sampleColumn];

  final pixelCount = frameWidth * frameHeight;
  while (bit + width <= data.length * 8) {
    final start = bit >> 3;
    var code = data[start];
    if (start + 1 < data.length) code |= data[start + 1] << 8;
    if (start + 2 < data.length) code |= data[start + 2] << 16;
    code = (code >> (bit & 7)) & ((1 << width) - 1);
    bit += width;
    if (code == clear) {
      width = minimum + 1;
      next = end + 1;
      previous = -1;
      continue;
    }
    if (code == end) break;
    if (code > next || code == next && previous < 0) {
      throw const FormatException('Invalid GIF raster.');
    }

    var cursor = code == next ? previous : code;
    final length =
        (cursor < clear ? 1 : lengths[cursor]) + (code == next ? 1 : 0);
    // Skip dictionary phrases that contain no thumbnail samples.
    if (sampleRow < sourceRows.length && samplePosition() < seen + length) {
      var used = 0;
      if (code == next) stack[used++] = first;
      while (cursor >= clear) {
        stack[used++] = tails[cursor];
        cursor = prefixes[cursor];
      }
      stack[used++] = cursor;
      while (sampleRow < sourceRows.length && samplePosition() < seen + used) {
        final at = samplePosition();
        output[sourceRows[sampleRow].$2 * columns.length + sampleColumn] =
            stack[used - 1 - (at - seen)];
        sampleColumn++;
        if (sampleColumn == columns.length) {
          sampleColumn = 0;
          sampleRow++;
        }
      }
    }
    // The dictionary retains the leading pixel even when its phrase wasn't sampled.
    first = cursor < clear ? cursor : firstColors[cursor];
    if (previous >= 0 && next < 4096) {
      prefixes[next] = previous;
      tails[next] = first;
      firstColors[next] = previous < clear ? previous : firstColors[previous];
      lengths[next] = (previous < clear ? 1 : lengths[previous]) + 1;
      next++;
      if (width < 12 && next == 1 << width) width++;
    }
    previous = code;
    seen += length;
    if (seen > pixelCount) throw const FormatException('Oversized GIF raster.');
  }
  if (seen != pixelCount || sampleRow != sourceRows.length) {
    throw const FormatException('Incomplete GIF raster.');
  }
  return output;
}

void _encodeRaster(BytesBuilder result, int minimum, Uint8List pixels) {
  final clear = 1 << minimum;
  final end = clear + 1;
  var width = minimum + 1;
  var next = end + 1;
  var pending = 0;
  var bits = 0;
  final compressed = BytesBuilder();
  void writeCode(int code) {
    pending |= code << bits;
    bits += width;
    while (bits >= 8) {
      compressed.addByte(pending & 255);
      pending >>= 8;
      bits -= 8;
    }
  }

  final codes = <int, int>{};
  writeCode(clear);
  var prefix = pixels.first;
  for (var i = 1; i < pixels.length; i++) {
    final pixel = pixels[i];
    final key = prefix << 8 | pixel;
    if (codes[key] case final found?) {
      prefix = found;
    } else {
      writeCode(prefix);
      if (next < 4096) {
        codes[key] = next++;
        if (width < 12 && next > 1 << width) width++;
      } else {
        writeCode(clear);
        width = minimum + 1;
        next = end + 1;
        codes.clear();
      }
      prefix = pixel;
    }
  }
  writeCode(prefix);
  if (width < 12 && next == 1 << width) width++;
  writeCode(end);
  if (bits != 0) compressed.addByte(pending);
  final data = compressed.takeBytes();
  result.addByte(minimum);
  for (var at = 0; at < data.length; at += 255) {
    final count = math.min(255, data.length - at);
    result
      ..addByte(count)
      ..add(Uint8List.sublistView(data, at, at + count));
  }
  result.addByte(0);
}
