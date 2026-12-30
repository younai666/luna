import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_photo_picker.dart';

const _long = LunaPickedPhoto(path: '/long.png', name: 'long.png');
const _normal = LunaPickedPhoto(path: '/normal.png', name: 'normal.png');

LunaEncodedPhoto _image(String data, {int slices = 0}) => LunaEncodedPhoto(
  mimeType: 'image/jpeg',
  base64Data: data,
  sliceCount: slices,
);

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('slice planning requires 3:1 and an actual loss of resolution', () {
    expect(LunaPhotoPicker.visionSliceCount(600, 1799), 0);
    expect(LunaPhotoPicker.visionSliceCount(600, 1800), 2);
    expect(LunaPhotoPicker.visionSliceCount(1800, 600), 2);
    expect(LunaPhotoPicker.visionSliceCount(400, 1536), 0);
    expect(LunaPhotoPicker.visionSliceCount(800, 3400), 3);
    expect(LunaPhotoPicker.visionSliceCount(800, 12000), 4);
    expect(LunaPhotoPicker.visionSliceCount(0, 1800), 0);
  });

  test('slices are all-or-nothing after reserving every whole image', () async {
    var sliceCalls = 0;
    final entries = [
      const MapEntry('new', _long),
      const MapEntry('new', _normal),
      const MapEntry('old', _normal),
    ];
    Future<Map<String, List<String>>> encode(int slots, int bytes) async {
      final result = await encodeVisionWindow(
        entries,
        loadPhoto: (photo) async =>
            photo == _long ? _image('long', slices: 2) : _image('photo'),
        loadSlices: (photo, count) async {
          expect(photo, _long);
          expect(count, 2);
          sliceCalls++;
          return [_image('slice1'), _image('slice2')];
        },
        isCurrent: () => true,
        maxVisionImagesInWindow: slots,
        maxEncodedBytes: bytes,
      );
      return result.map(
        (id, photos) =>
            MapEntry(id, [for (final photo in photos) photo.base64Data]),
      );
    }

    final originals = {
      'new': ['long', 'photo'],
      'old': ['photo'],
    };
    expect(await encode(3, 22), originals);
    expect(sliceCalls, 0);
    expect(await encode(4, 21), originals);
    expect(sliceCalls, 1);
    final sliced = {
      'new': ['slice1', 'slice2', 'photo'],
      'old': ['photo'],
    };
    expect(await encode(4, 22), sliced);
    expect(await encode(4, 22), sliced);
  });

  test(
    'vision channel keeps ordinary photos and reads slices in order',
    () async {
      const channel = MethodChannel('com.luna.luna/media');
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(channel, (call) async {
        if (call.method == 'encodePhotoForVision') {
          final args = Map<String, dynamic>.from(call.arguments as Map);
          final long = args['path'] == _long.path;
          return {
            'mimeType': 'image/png',
            'base64': 'original',
            if (long) ...{'sliceWidth': 600, 'sliceHeight': 1800},
          };
        }
        expect(call.method, 'encodePhotoSlicesForVision');
        expect(call.arguments, {'path': _long.path, 'count': 2});
        return [
          {'mimeType': 'image/jpeg', 'base64': 'top'},
          {'mimeType': 'image/jpeg', 'base64': 'bottom'},
        ];
      });
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));

      final ordinary = (await LunaPhotoPicker.encodePhotoForVision(_normal))!;
      expect(
        (ordinary.mimeType, ordinary.base64Data, ordinary.sliceCount),
        ('image/png', 'original', 0),
      );
      final whole = (await LunaPhotoPicker.encodePhotoForVision(_long))!;
      final slices = await LunaPhotoPicker.encodePhotoSlicesForVision(
        _long,
        whole.sliceCount,
      );
      expect(slices.map((image) => image.base64Data), ['top', 'bottom']);
    },
  );

  test(
    'an earlier sliced photo stays stable when a new whole photo fits',
    () async {
      const older = LunaPickedPhoto(path: '/earlier.png', name: 'earlier.png');
      final result = await encodeVisionWindow(
        [const MapEntry('new', _long), const MapEntry('old', older)],
        loadPhoto: (photo) async => _image(photo.name, slices: 3),
        loadSlices: (photo, count) async {
          expect(photo, older);
          return [_image('top'), _image('middle'), _image('bottom')];
        },
        isCurrent: () => true,
        maxVisionImagesInWindow: 4,
      );
      expect(result['old']!.map((part) => part.base64Data), [
        'top',
        'middle',
        'bottom',
      ]);
      expect(result['new']!.single.base64Data, _long.name);
    },
  );

  test(
    'default unlimited vision window preserves all earlier images and slices when 5+ photos accumulate',
    () async {
      final p1 = const LunaPickedPhoto(path: '/p1.png', name: 'p1.png');
      final photos = [
        MapEntry('m1', p1),
        for (var i = 2; i <= 6; i++)
          MapEntry('m$i', LunaPickedPhoto(path: '/p$i.png', name: 'p$i.png')),
      ];

      Future<Map<String, List<String>>> runThroughTurn(int count) async {
        final encoded = await encodeVisionWindow(
          photos.take(count).toList().reversed,
          loadPhoto: (photo) async => photo == p1
              ? _image('p1_whole', slices: 3)
              : _image(photo.name),
          loadSlices: (photo, count) async => [
            _image('p1_s1'),
            _image('p1_s2'),
            _image('p1_s3'),
          ],
          isCurrent: () => true,
        );
        return encoded.map(
          (key, value) =>
              MapEntry(key, [for (final item in value) item.base64Data]),
        );
      }

      final turn1 = await runThroughTurn(1);
      final turn6 = await runThroughTurn(6);
      expect(turn1['m1'], ['p1_s1', 'p1_s2', 'p1_s3']);
      expect(turn6['m1'], turn1['m1']);
      for (var i = 2; i <= 6; i++) {
        expect(turn6['m$i'], ['p$i.png']);
      }
    },
  );
}
