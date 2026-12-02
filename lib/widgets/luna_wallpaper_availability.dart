import 'dart:io';

import 'package:flutter/widgets.dart';

/// Caches the asynchronous existence check for the current wallpaper path.
class LunaWallpaperAvailability extends StatefulWidget {
  const LunaWallpaperAvailability({
    super.key,
    required this.path,
    required this.builder,
  });

  final String path;
  final Widget Function(BuildContext context, String? existingPath) builder;

  @override
  State<LunaWallpaperAvailability> createState() =>
      _LunaWallpaperAvailabilityState();
}

class _LunaWallpaperAvailabilityState extends State<LunaWallpaperAvailability> {
  String? _existingPath;
  int _generation = 0;

  @override
  void initState() {
    super.initState();
    _checkPath();
  }

  @override
  void didUpdateWidget(covariant LunaWallpaperAvailability oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.path != oldWidget.path) _checkPath();
  }

  Future<void> _checkPath() async {
    final generation = ++_generation;
    final path = widget.path;
    if (path.isEmpty) {
      _existingPath = null;
      return;
    }
    String? existingPath;
    try {
      if (await File(path).exists()) existingPath = path;
    } on FileSystemException {
      // An inaccessible file has the same solid fallback as a missing one.
    }
    if (mounted && generation == _generation && _existingPath != existingPath) {
      setState(() => _existingPath = existingPath);
    }
  }

  @override
  Widget build(BuildContext context) => widget.builder(context, _existingPath);
}
