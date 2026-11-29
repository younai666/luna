import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_rust_bridge.dart';

class _DeviceTime extends Fake implements DateTime {
  _DeviceTime(this.timeZoneOffset);

  @override
  final Duration timeZoneOffset;

  @override
  String toIso8601String() => '2026-11-30T08:15:00.123456';
}

void main() {
  test('device local time keeps the wall clock and signed UTC offset', () {
    for (final (offset, suffix) in [
      (const Duration(hours: 5, minutes: 45), '+05:45'),
      (const Duration(hours: -3, minutes: -30), '-03:30'),
      (const Duration(minutes: -30), '-00:30'),
      (Duration.zero, '+00:00'),
    ]) {
      expect(
        LunaRustBridge.formatDeviceLocalTime(_DeviceTime(offset)),
        '2026-11-30T08:15:00$suffix',
      );
    }
  });
}
