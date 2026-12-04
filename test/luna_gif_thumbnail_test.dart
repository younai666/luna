import 'dart:convert';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/widgets/luna_gif_thumbnail.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  test(
    'GIF preview downsamples pixels, retaining every frame and delay',
    () async {
      final original = base64Decode(
        'R0lGODlhMAAgAIMAAJdAMps8Mp84MqM0MqcwMqssMq8oMrMkMrcgMrscMr8YMsMUMi1QhwAAAAAAAAAAACH/C05FVFNDQVBFMi4wAwEAAAAh+QQEBgAAACwAAAAAMAAgAAAI/wAXLGDAQIECggkSEESAgOCBAwQNGCBYoABBAgQIDhhAUIAAggECEAQAgKBAggYRKmTA0CFEBhIpWmSAUSNHBh5BimRA0uTAggcZJFzYkMHDiBMZVLyYkcHGjh8ZhBxZksFJoCqJukQqk6lNqDqp+kQZdCjLokdhJl1Ks+lTnFGn8qx6NaXQlS2NvoypdGZNpzdzSt3Z0+pPu2bzpuXL9u9bwXIL1y2LF+3etX7dBo5LmO5hylr1cu3rFTDYwWINk816dqvarm2/wg07dyzWu6EXYy79mHPqyawVX4bteDNtyZ+DWx7dWPPpyJ5X424t+jXp2KZno66t+nbi5daby5iG3Nk24squGWce75s78OnCma/PTv53cvjg1fM2vh259O/p7YZdb8dF5x161ek3IH/QmQcadboR55x2DXZ3Xm7DXVfcc+VZ+GB84c1HYH8GXghhhuLR155/B2Io334c2vcfghFqOGF97t0HYIICbkhhh+/tWGOKI1YYJI0oisggkDoi+eKCMeY4o4shwvijjC2e+KSPOBYWEAAh+QQJDQAOACwJAAcAFgAPAIMo5lotUIeXQDKbPDKfODKjNDKnMDKrLDKvKDKzJDK3IDK7HDK/GDLDFDIAAAAAAAAIIAABCBxIsKDBgwgTKlzIsKHDhxAjSpxIsaLFixgzFgwIACH5BAwWAAAALAAAAAAwACAAg8gKvrcgMrscMr8YMsMUMpdAMps8Mp84MqM0MqcwMqssMq8oMrMkMi1QhwAAAAAAAAj/AAkQaNBgwACCAgQQDBCAIAMGBBcsIKhAAcEECQgiQEDwwAGCBgwQLFCAoECCBhEqbMDQIcQGEilabIBRI8cGHkGKbEDS5MCCBxskXNiwwcOIExtUvJixwcaOHxuEHFmywUmgKom6RCqTqU2oOqn6RBl0KMuiR2EmXUqz6VOcUafyrHo1pdCVLY2+jKl0Zk2nN3NK3dnT6k+7ZvOm5cv271vBcgvXLYsX7d61ft0GjkuY7mHKWvVy7esVMNjBYg2TzXp2q9qubb/CDTt3LNa7WgHo3s27t2/ekT2vxt36t/HjAILbRly5AfLnwDsvB10cOnTlqm8nbmj9uvTszHN3bEeOfTLrluPJfzdPHH164+U/n+f+/nf84dud1/d9X3vz/fytJ1979AG4W3/hVWegbghS596CyQmI338QRpgae/lVaGFt4DlY4IINzqcfhCESOCKIEvonHokpJvggihcOmJ9or5EWm2mzocZhQAA7',
      );
      final bytes = resizeGifForCover(original, 24, 16);
      final full = await ui.instantiateImageCodec(original);
      final preview = await ui.instantiateImageCodec(bytes);
      addTearDown(full.dispose);
      addTearDown(preview.dispose);
      expect(preview.frameCount, 3);
      expect(preview.repetitionCount, full.repetitionCount);
      for (var i = 0; i < full.frameCount; i++) {
        final originalFrame = await full.getNextFrame();
        final previewFrame = await preview.getNextFrame();
        try {
          expect(previewFrame.duration, originalFrame.duration);
          expect(previewFrame.image.width, 24);
          expect(previewFrame.image.height, 16);
          final actual = (await previewFrame.image.toByteData())!;
          final expected = (await originalFrame.image.toByteData())!;
          for (var y = 0; y < 16; y++) {
            for (var x = 0; x < 24; x++) {
              expect(
                actual.getUint32((y * 24 + x) * 4),
                expected.getUint32((2 * y * 48 + 2 * x) * 4),
              );
            }
          }
        } finally {
          originalFrame.image.dispose();
          previewFrame.image.dispose();
        }
      }
      expect(identical(resizeGifForCover(original, 48, 32), original), isTrue);
    },
  );
}
