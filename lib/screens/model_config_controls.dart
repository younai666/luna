import 'dart:math' as math;

import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

enum ModelDropletMode { closed, pickPrimary, catalog }

mixin ModelDropletState<T extends StatefulWidget> on State<T>, TickerProvider {
  static const _openSpring = SpringDescription(
    mass: 1,
    stiffness: 300,
    damping: 21.5,
  );
  static const _closeSpring = SpringDescription(
    mass: 1,
    stiffness: 410,
    damping: 33,
  );
  static const _tolerance = Tolerance(distance: 0.004, velocity: 0.02);

  @protected
  late final dropletController = AnimationController.unbounded(vsync: this);
  ModelDropletMode _mode = ModelDropletMode.closed;
  ModelDropletMode _renderedMode = ModelDropletMode.pickPrimary;
  int _generation = 0;

  @protected
  ModelDropletMode get dropletMode => _mode;
  @protected
  ModelDropletMode get renderedDropletMode => _renderedMode;
  @protected
  bool get isDropletOpen => _mode != ModelDropletMode.closed;
  @protected
  bool get retargetsOpenDroplet => false;

  @protected
  void toggleDroplet(ModelDropletMode target) {
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    if (_mode == target) {
      closeDroplet();
      return;
    }
    final wasOpen = isDropletOpen;
    setState(() {
      _mode = target;
      _renderedMode = target;
    });
    final start = dropletController.value.clamp(
      0.0,
      retargetsOpenDroplet ? 1.08 : 1.0,
    );
    _animate(
      _openSpring,
      retargetsOpenDroplet && wasOpen ? math.min(start, 0.72) : start,
      1.0,
      retargetsOpenDroplet ? (wasOpen ? 1.8 : 2.6) : 2.4,
    );
  }

  @protected
  void closeDroplet() {
    if (!isDropletOpen && dropletController.value <= 0.001) return;
    setState(() => _mode = ModelDropletMode.closed);
    _animate(_closeSpring, dropletController.value.clamp(0.0, 1.08), 0.0, -2.4);
  }

  void _animate(
    SpringDescription spring,
    double start,
    double end,
    double velocity,
  ) {
    final generation = ++_generation;
    dropletController
        .animateWith(
          SpringSimulation(spring, start, end, velocity, tolerance: _tolerance),
        )
        .whenComplete(() {
          if (mounted &&
              generation == _generation &&
              !dropletController.isAnimating) {
            dropletController.value = end;
          }
        });
  }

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
