import 'dart:typed_data';

import 'package:luna/src/rust/api/moments.dart';
import 'package:luna/src/rust/frb_generated.dart';

class MomentDraftsFixture extends RustLibApi {
  final drafts = <(int?, int?, bool), MomentDraftDto>{};
  @override
  Future<MomentDraftDto?> crateApiMomentsMomentDraft({
    int? post,
    int? replyTo,
    required bool withPhoto,
  }) async => drafts[(post, replyTo, withPhoto)];
  @override
  Future<void> crateApiMomentsSaveMomentDraft({
    int? post,
    int? replyTo,
    required bool withPhoto,
    required String body,
    Uint8List? photo,
  }) async {
    final key = (post, replyTo, withPhoto);
    drafts[key] = MomentDraftDto(
      body: body,
      photo: photo ?? drafts[key]?.photo,
    );
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}
