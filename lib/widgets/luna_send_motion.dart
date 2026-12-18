import 'package:flutter/material.dart';

/// Per chat, not per model request. Only a committed local message owns a launch.
class LunaSendMotion {
  final editor = GlobalKey();
  final photos = GlobalKey();
  Offset? stickerTap;
  final _origins = <String, Rect>{};
  Duration _replyAfter = Duration.zero;

  Rect? measure({bool withPhotos = false}) {
    final anchor = (withPhotos ? photos : editor).currentContext;
    if (anchor == null || MediaQuery.disableAnimationsOf(anchor)) return null;
    final box = anchor.findRenderObject() as RenderBox;
    if (!box.hasSize) return null;
    final rect = box.localToGlobal(Offset.zero) & box.size;
    if (!withPhotos) return rect;
    return Rect.fromLTWH(rect.left, rect.top, rect.height, rect.height);
  }

  Rect? get sticker {
    final tap = stickerTap;
    stickerTap = null;
    return tap == null
        ? null
        : Rect.fromCenter(center: tap, width: 64, height: 64);
  }

  void commit(String? id, Rect? source) {
    if (id == null || source == null) return;
    _origins[id] = source;
    // An off-screen send must not replay when the user returns to the tail.
    if (_origins.length > 8) _origins.remove(_origins.keys.first);
  }

  Rect? take(String id) {
    final source = _origins.remove(id);
    if (source != null) {
      _replyAfter =
          WidgetsBinding.instance.currentFrameTimeStamp +
          const Duration(milliseconds: 90);
    }
    return source;
  }

  // Offset only the paint animation if a reply arrives mid-launch. No timer
  // and no changes to delivery, storage, or subsequent message spacing.
  Duration get replyLead {
    final remaining =
        _replyAfter - WidgetsBinding.instance.currentFrameTimeStamp;
    return remaining.isNegative ? Duration.zero : remaining;
  }
}
