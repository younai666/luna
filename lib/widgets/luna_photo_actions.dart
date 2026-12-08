import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_sticker_library.dart';
import 'package:luna/widgets/luna_action_capsule.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_sticker_grid.dart';

class LunaPhotoActions extends StatefulWidget {
  const LunaPhotoActions({
    super.key,
    required this.path,
    required this.child,
    this.onTap,
    this.onReply,
  });
  final String path;
  final Widget child;
  final VoidCallback? onTap;
  final VoidCallback? onReply;

  @override
  State<LunaPhotoActions> createState() => _LunaPhotoActionsState();
}

class _LunaPhotoActionsState extends State<LunaPhotoActions> {
  final OverlayPortalController _overlay = OverlayPortalController();
  Offset _anchor = Offset.zero;
  LocalHistoryEntry? _history;
  bool _saving = false;
  bool _retracting = false;

  void _show(LongPressStartDetails details) {
    final route = ModalRoute.of(context);
    if (_history != null || _saving || route == null || !route.isCurrent) {
      return;
    }
    HapticFeedback.selectionClick();
    _anchor = details.globalPosition;
    if (_retracting) setState(() => _retracting = false);
    final entry = _history = LocalHistoryEntry(
      onRemove: () {
        _history = null;
        if (mounted) setState(() => _retracting = true);
      },
    );
    route.addLocalHistoryEntry(entry);
    _overlay.show();
  }

  Future<void> _save() async {
    if (_saving) return;
    _history?.remove();
    _saving = true;
    try {
      await LunaPhotoPicker.saveOriginalToGallery(widget.path);
      LunaDiagnostics.record(LunaEvent.mediaSaved);
      if (mounted) showLunaToast(context, '已保存到相册');
    } on Exception {
      LunaDiagnostics.record(LunaEvent.mediaSaveFailed);
      if (mounted) showLunaToast(context, '无法保存到相册', isError: true);
    } finally {
      _saving = false;
    }
  }

  Future<void> _saveSticker() async {
    if (_saving) return;
    _history?.remove();
    _saving = true;
    try {
      await runLunaStickerImport(
        context,
        () => LunaStickerLibrary.savePhoto(widget.path),
      );
    } finally {
      _saving = false;
    }
  }

  @override
  void dispose() {
    // Remove a menu's back entry if a feed item leaves the widget tree.
    final entry = _history;
    if (entry != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) => entry.remove());
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return OverlayPortal(
      overlayLocation: OverlayChildLocation.rootOverlay,
      controller: _overlay,
      overlayChildBuilder: (context) => IgnorePointer(
        ignoring: _retracting,
        child: ExcludeSemantics(
          excluding: _retracting,
          child: Stack(
            children: [
              Positioned.fill(
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: () => _history?.remove(),
                ),
              ),
              LunaActionCapsule(
                anchor: _anchor,
                retracting: _retracting,
                onRetracted: _overlay.hide,
                actions: [
                  if (widget.path.isNotEmpty)
                    (label: '保存', key: null, onTap: _save),
                  if (widget.path.isNotEmpty)
                    (label: '存为表情包', key: null, onTap: _saveSticker),
                  if (widget.onReply case final reply?)
                    (
                      label: '引用',
                      key: null,
                      onTap: () {
                        _history?.remove();
                        reply();
                      },
                    ),
                ],
              ),
            ],
          ),
        ),
      ),
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: widget.onTap,
        onLongPressStart: _show,
        child: widget.child,
      ),
    );
  }
}
