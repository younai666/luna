import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';

enum ModelDropletMode { closed, pickPrimary, catalog }

mixin ModelDropletState<T extends StatefulWidget> on State<T>, TickerProvider {
  @protected
  late final dropletController = AnimationController.unbounded(vsync: this);
  ModelDropletMode _mode = ModelDropletMode.closed;
  ModelDropletMode _renderedMode = ModelDropletMode.pickPrimary;

  @protected
  ModelDropletMode get dropletMode => _mode;
  @protected
  ModelDropletMode get renderedDropletMode => _renderedMode;
  @protected
  bool get isDropletOpen => _mode != ModelDropletMode.closed;

  @protected
  void toggleDroplet(ModelDropletMode target) {
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    if (_mode == target) {
      closeDroplet();
      return;
    }
    if (_renderedMode != target && dropletController.value > .002) {
      setState(() => _mode = target);
      _animate(0).then((_) {
        if (!mounted || _mode != target) return;
        setState(() => _renderedMode = target);
        _animate(1);
      });
      return;
    }
    setState(() {
      _mode = target;
      _renderedMode = target;
    });
    _animate(1);
  }

  @protected
  void closeDroplet() {
    if (!isDropletOpen) return;
    setState(() => _mode = ModelDropletMode.closed);
    _animate(0);
  }

  Future<void> _animate(double target) => LunaGlassMotion.settle(
    dropletController,
    target,
    disableAnimations: MediaQuery.disableAnimationsOf(context),
  );

  @override
  void dispose() {
    dropletController.dispose();
    super.dispose();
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
