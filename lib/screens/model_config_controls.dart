import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

mixin ModelPickerState<T extends StatefulWidget> on State<T>, TickerProvider {
  @protected
  late final modelPickerMotion = AnimationController(vsync: this);
  bool _modelPickerOpen = false;

  @protected
  bool get isModelPickerOpen => _modelPickerOpen;

  @protected
  void toggleModelPicker() {
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    setModelPickerOpen(!isModelPickerOpen);
  }

  @protected
  void setModelPickerOpen(bool open) {
    if (_modelPickerOpen == open) return;
    setState(() => _modelPickerOpen = open);
    LunaGlassMotion.settle(
      modelPickerMotion,
      open ? 1 : 0,
      reverse: !open,
      disableAnimations: MediaQuery.disableAnimationsOf(context),
    );
  }

  @override
  void dispose() {
    modelPickerMotion.dispose();
    super.dispose();
  }
}

class LunaModelPicker extends StatelessWidget {
  const LunaModelPicker({
    super.key,
    required this.rowKey,
    required this.motion,
    required this.expanded,
    required this.primaryModel,
    required this.models,
    required this.accent,
    required this.onToggle,
    required this.onSelect,
    required this.onDelete,
    this.onFetch,
    this.onAdd,
    this.filledGlyph = false,
  });

  static const panelKey = Key('luna_model_picker_panel');
  static const fetchKey = Key('luna_model_picker_fetch');
  static const addKey = Key('luna_model_picker_add');

  final Key rowKey;
  final Animation<double> motion;
  final bool expanded;
  final String primaryModel;
  final List<ModelCatalogEntry> models;
  final Color accent;
  final VoidCallback onToggle;
  final ValueChanged<String>? onSelect;
  final ValueChanged<String>? onDelete;
  final VoidCallback? onFetch;
  final VoidCallback? onAdd;
  final bool filledGlyph;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Semantics(
        expanded: expanded,
        child: LunaSettingsRow(
          rowKey: rowKey,
          title: '选择模型',
          trailingText: primaryModel.isEmpty ? '未选择' : primaryModel,
          highlightValue: primaryModel.isNotEmpty,
          wrapValue: primaryModel.isNotEmpty,
          icon: (color) => LunaGlyph.sparkleStar(
            size: 19.5,
            color: color,
            filled: filledGlyph,
          ),
          chevronProgress: motion,
          onTap: onToggle,
        ),
      ),
      LunaModelOptions(
        motion: motion,
        expanded: expanded,
        models: [for (final model in models) model.id],
        primaryModel: primaryModel,
        accent: accent,
        onSelect: onSelect,
        onFetch: onFetch,
        onAdd: onAdd,
        onDelete: onDelete,
        removable: true,
      ),
    ],
  );
}

/// Shared inset picker. Preset choices can have localized names and no delete action.
class LunaModelOptions extends StatelessWidget {
  const LunaModelOptions({
    super.key,
    required this.motion,
    required this.expanded,
    required this.models,
    required this.primaryModel,
    required this.accent,
    required this.onSelect,
    this.labels = const {},
    this.onFetch,
    this.onAdd,
    this.onDelete,
    this.removable = false,
  });
  final Animation<double> motion;
  final bool expanded;
  final List<String> models;
  final Map<String, String> labels;
  final String primaryModel;
  final Color accent;
  final ValueChanged<String>? onSelect, onDelete;
  final VoidCallback? onFetch, onAdd;
  final bool removable;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final duration = LunaGlassMotion.shortDuration(context);
    final Color panelColor = isStandard
        ? (scheme.brightness == Brightness.dark
              ? scheme.surfaceContainerHighest
              : scheme.surfaceContainerHigh)
        : foreground.withValues(alpha: .065);
    final options = AnimatedSize(
      duration: duration,
      curve: LunaGlassMotion.ease,
      alignment: Alignment.topCenter,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (models.isNotEmpty)
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: 220),
              child: ListView.separated(
                primary: false,
                shrinkWrap: true,
                padding: EdgeInsets.zero,
                physics: const BouncingScrollPhysics(),
                itemCount: models.length,
                separatorBuilder: (_, _) => const LunaGlassCardDivider(),
                itemBuilder: (itemContext, index) =>
                    _modelRow(itemContext, models[index], foreground, duration),
              ),
            ),
          if (models.isEmpty)
            LunaSettingsRow(
              rowKey: LunaModelPicker.fetchKey,
              icon: (color) => LunaGlyph.refresh(color: color),
              title: '获取模型',
              showChevron: false,
              verticalPadding: 12,
              onTap: onFetch,
            ),
          if (onAdd != null) ...[
            const LunaGlassCardDivider(),
            LunaSettingsRow(
              rowKey: LunaModelPicker.addKey,
              icon: (color) => LunaGlyph.plus(size: 15, color: color),
              title: '手动添加',
              showChevron: false,
              verticalPadding: 12,
              onTap: onAdd,
            ),
          ],
        ],
      ),
    );
    final shape = prism.AppShape.all(prism.AppCorner.lg);
    return AnimatedBuilder(
      animation: motion,
      builder: (context, child) {
        if (!expanded && motion.isDismissed) return const SizedBox.shrink();
        final progress = motion.value;
        // Resize the surface itself so both lower corners stay round in motion.
        return Padding(
          padding: EdgeInsets.fromLTRB(12, 0, 12, 12 * progress),
          child: Opacity(
            opacity: progress,
            child: Material(
              key: LunaModelPicker.panelKey,
              color: panelColor,
              shape: shape,
              clipBehavior: Clip.antiAlias,
              child: Align(
                alignment: Alignment.topCenter,
                heightFactor: progress,
                child: child,
              ),
            ),
          ),
        );
      },
      child: IgnorePointer(
        ignoring: !expanded,
        child: ExcludeSemantics(
          excluding: !expanded,
          child: ExcludeFocus(
            excluding: !expanded,
            child: RepaintBoundary(child: options),
          ),
        ),
      ),
    );
  }

  Widget _modelRow(
    BuildContext context,
    String model,
    Color ink,
    Duration duration,
  ) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color activeColor = accent;
    final Color onActiveColor = LunaColors.onFill(accent);
    final Color trashColor = isStandard
        ? scheme.onSurfaceVariant
        : ink.withValues(alpha: .73);
    final selected = model == primaryModel;
    return Semantics(
      key: ValueKey(model),
      selected: selected,
      child: LunaSettingsRow(
        title: labels[model] ?? model,
        wrapTitle: true,
        verticalPadding: removable ? 3 : 13,
        leading: SizedBox.square(
          dimension: 22,
          child: AnimatedScale(
            duration: duration,
            curve: LunaGlassMotion.ease,
            scale: selected ? 1 : .75,
            child: AnimatedOpacity(
              duration: duration,
              opacity: selected ? 1 : 0,
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: activeColor,
                  shape: BoxShape.circle,
                  border: isStandard
                      ? null
                      : Border.all(
                          width: .65,
                          color: ink.withValues(alpha: .28),
                        ),
                ),
                child: Center(
                  child: LunaGlyph.check(size: 13, color: onActiveColor),
                ),
              ),
            ),
          ),
        ),
        showChevron: false,
        onTap: onSelect == null ? null : () => onSelect!(model),
        actions: removable
            ? [
                Semantics(
                  container: true,
                  excludeSemantics: true,
                  button: true,
                  enabled: onDelete != null,
                  label: '移除 $model',
                  onTap: onDelete == null ? null : () => onDelete!(model),
                  child: prism.PressSurface(
                    fill: const Color(0x00000000),
                    shape: const CircleBorder(),
                    inkColor: trashColor,
                    inert: onDelete == null,
                    showsHover: onDelete != null,
                    onPressed: onDelete == null
                        ? null
                        : () {
                            HapticFeedback.selectionClick();
                            onDelete!(model);
                          },
                    child: Center(
                      child: LunaGlyph.trash(size: 16, color: trashColor),
                    ),
                  ),
                ),
              ]
            : const [],
      ),
    );
  }
}

class LunaModelNetworkActions extends StatelessWidget {
  const LunaModelNetworkActions({
    super.key,
    required this.fetchKey,
    required this.testKey,
    required this.fetching,
    required this.testing,
    required this.onFetch,
    required this.onTest,
    this.preview = false,
    this.showFetch = true,
    this.verifySpeech = false,
  });

  final Key fetchKey;
  final Key testKey;
  final bool fetching;
  final bool testing;
  final VoidCallback? onFetch;
  final VoidCallback? onTest;
  final bool preview, showFetch, verifySpeech;

  @override
  Widget build(BuildContext context) {
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    return Row(
      children: [
        if (showFetch) ...[
          Expanded(
            child: _action(
              context,
              key: fetchKey,
              label: verifySpeech
                  ? (fetching ? '识别中…' : '测试识别')
                  : fetching
                  ? '获取中…'
                  : '获取模型',
              busy: fetching,
              rimAngle: -.86,
              icon: LunaGlyph.refresh(color: ink, size: 18),
              onTap: onFetch,
            ),
          ),
          const SizedBox(width: 12),
        ],
        Expanded(
          child: _action(
            context,
            key: testKey,
            label: preview
                ? (testing ? '试听中…' : '试听')
                : (testing ? '测试中…' : '测试连接'),
            busy: testing,
            rimAngle: .38,
            icon: preview
                ? LunaSmoothGlyphIcon(
                    LunaGlyphs.speaker,
                    color: ink,
                    size: 18,
                  )
                : LunaGlyph.pulseBolt(color: ink, size: 18),
            onTap: onTest,
          ),
        ),
      ],
    );
  }

  Widget _action(
    BuildContext context, {
    required Key key,
    required String label,
    required bool busy,
    required double rimAngle,
    required Widget icon,
    required VoidCallback? onTap,
  }) {
    final duration = LunaGlassMotion.shortDuration(context);
    return LunaSurface(
      key: key,
      borderRadius: prism.AppCorner.xl,
      rimIntensity: .64,
      frostStrength: .36,
      rimAngleRad: rimAngle,
      onTap: onTap,
      semanticsLabel: label,
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 15),
      child: Row(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          AnimatedScale(
            duration: duration,
            curve: LunaGlassMotion.ease,
            scale: busy ? .82 : 1,
            child: icon,
          ),
          const SizedBox(width: 8),
          Flexible(
            child: AnimatedSwitcher(
              duration: duration,
              switchInCurve: LunaGlassMotion.ease,
              switchOutCurve: LunaGlassMotion.ease,
              child: Text(
                label,
                key: ValueKey(label),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: LunaBackdropStyle.glassForegroundOf(context),
                  fontSize: 14.5,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

EndpointValidationDto validateModelEndpoint<P>(
  P protocol,
  TextEditingController controller,
  EndpointValidationDto Function({
    required P protocol,
    required String rawBaseUrl,
  })
  validate,
) => validate(protocol: protocol, rawBaseUrl: controller.text);

void selectModelProtocol<P>({
  required P current,
  required P next,
  required TextEditingController controller,
  required String Function(P) defaultUrl,
  required ValueChanged<P> onSelect,
  required VoidCallback revalidate,
  bool cursorAtEnd = false,
}) {
  if (current == next) return;
  HapticFeedback.selectionClick();
  final currentUrl = controller.text.trim();
  onSelect(next);
  if (currentUrl.isEmpty || currentUrl == defaultUrl(current)) {
    final replacement = defaultUrl(next);
    final value = TextEditingValue(
      text: replacement,
      selection: cursorAtEnd
          ? TextSelection.collapsed(offset: replacement.length)
          : const TextSelection.collapsed(offset: -1),
    );
    if (value != controller.value) {
      controller.value = value;
      return;
    }
  }
  revalidate();
}

bool confirmModelEndpoint(
  BuildContext context,
  EndpointValidationDto check, {
  VoidCallback? onInvalid,
}) {
  if (check.isValid) return true;
  onInvalid?.call();
  showLunaToast(context, check.errorMessage, isError: true);
  return false;
}

List<ModelCatalogEntry> mergeModelCatalog(
  List<ModelCatalogEntry> current,
  List<ModelCatalogEntry> remote, {
  required bool preferManual,
}) {
  final manual = current.where((model) => model.isManual);
  if (preferManual) {
    final manualIds = {for (final model in manual) model.id};
    return [
      ...manual,
      for (final model in remote)
        if (!manualIds.contains(model.id)) model,
    ];
  }
  final remoteIds = {for (final model in remote) model.id};
  return [
    for (final model in manual)
      if (!remoteIds.contains(model.id)) model,
    ...remote,
  ];
}

/// Tracks a key slot explicitly saved or selected while editing an endpoint,
/// so probes against a not-yet-saved origin send that chosen key without
/// reusing credentials that belonged to a previously saved origin.
final class DraftEndpointKeyBinding {
  String? _slotId;
  String? _origin;

  static String? originOfUrl(String rawUrl) {
    final uri = Uri.tryParse(rawUrl);
    if (uri == null || !uri.hasScheme || uri.host.isEmpty) return null;
    final scheme = uri.scheme.toLowerCase();
    final port = uri.hasPort ? uri.port : (scheme == 'https' ? 443 : 80);
    return '$scheme://${uri.host.toLowerCase()}:$port';
  }

  static String? originOf(EndpointValidationDto endpoint) {
    if (!endpoint.isValid) return null;
    return originOfUrl(endpoint.normalizedBaseUrl);
  }

  void clear() {
    _slotId = null;
    _origin = null;
  }

  void authorize(String? slotId, EndpointValidationDto endpoint) {
    final origin = originOf(endpoint);
    if (slotId == null || slotId.isEmpty || origin == null) {
      clear();
      return;
    }
    _slotId = slotId;
    _origin = origin;
  }

  bool retainIfSameOrigin(EndpointValidationDto endpoint) {
    if (_origin != null && originOf(endpoint) != _origin) {
      clear();
      return true;
    }
    return false;
  }

  String? authorizedSlotFor(EndpointValidationDto endpoint) {
    final slotId = _slotId;
    final origin = _origin;
    if (slotId == null || origin == null) return null;
    return originOf(endpoint) == origin ? slotId : null;
  }
}
