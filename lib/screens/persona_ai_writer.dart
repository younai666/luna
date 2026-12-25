part of 'persona_screen.dart';

enum _AiWriterTarget {
  scene('场景'),
  persona('人设');

  const _AiWriterTarget(this.label);

  final String label;

  String get buttonLabel => 'AI 帮写$label';
  Key controlKey(String suffix) => Key('luna_persona_ai_${name}_$suffix');
}

class _AiDraftWriterDialog extends StatefulWidget {
  const _AiDraftWriterDialog({
    required this.target,
    required this.cardId,
    required this.name,
    required this.description,
    required this.characterSetting,
    required this.relationshipBaseline,
    required this.chatStyle,
    required this.currentScene,
  });

  final _AiWriterTarget target;
  final String? cardId;
  final String name;
  final String description;
  final String characterSetting;
  final String relationshipBaseline;
  final String chatStyle;
  final String currentScene;

  @override
  State<_AiDraftWriterDialog> createState() => _AiDraftWriterDialogState();
}

class _AiDraftWriterDialogState extends State<_AiDraftWriterDialog> {
  final TextEditingController _hintController = TextEditingController();
  final TextEditingController _previewController = TextEditingController();
  late final Listenable _edits = Listenable.merge([
    _hintController,
    _previewController,
  ]);

  bool _generating = false;
  bool _dismissed = false;
  String? _lastPreview;
  String _lastHint = '';
  bool get _hasResult => _lastPreview != null;
  bool get _isScene => widget.target == _AiWriterTarget.scene;
  String get _initialDraft =>
      _isScene ? widget.currentScene : widget.characterSetting;
  String get _hint => _hintController.text.trim();
  String get _newHint => _hint == _lastHint ? '' : _hint;
  bool get _wantsAlternative =>
      _hasResult &&
      _previewController.text.trim() == _lastPreview &&
      _newHint.isEmpty;
  String? _errorText;
  String? _usedModel;
  int? _activeRequestId;

  @override
  void dispose() {
    _cancelRequest();
    _hintController.dispose();
    _previewController.dispose();
    super.dispose();
  }

  void _cancelRequest() {
    LunaRustBridge.cancelRequest(_activeRequestId);
    _activeRequestId = null;
  }

  Future<void> _generate() async {
    if (_generating) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    setState(() {
      _generating = true;
      _errorText = null;
    });
    final hint = _hint;
    final previous = _wantsAlternative ? _lastPreview : null;
    final draft = _hasResult && previous == null
        ? _previewController.text.trim()
        : _initialDraft;
    final userHint = _isScene ? _newHint : hint;
    try {
      await LunaRustBridge.ensureInitialized();
      if (!mounted || _dismissed) return;
      final requestId = _activeRequestId = LunaRustBridge.beginRequest();
      final result = await _writeDraft(draft, previous, userHint, requestId);
      if (!mounted || _dismissed) return;
      if (result.ok) {
        setState(() {
          _previewController.text = result.text;
          _lastPreview = _previewController.text;
          _lastHint = hint;
          _usedModel = result.usedModel.trim().isEmpty
              ? null
              : result.usedModel.trim();
        });
      } else {
        setState(() {
          _errorText = result.errorMessage.trim().isNotEmpty
              ? result.errorMessage.trim()
              : '${widget.target.label}生成失败，请稍后重试';
        });
      }
    } catch (error) {
      if (mounted && !_dismissed) setState(() => _errorText = '$error');
    } finally {
      _cancelRequest();
      if (mounted && !_dismissed) setState(() => _generating = false);
    }
  }

  Future<({bool ok, String text, String errorMessage, String usedModel})>
  _writeDraft(
    String draft,
    String? previous,
    String hint,
    int? requestId,
  ) async {
    if (_isScene) {
      final result = await LunaRustBridge.generateSceneDraft(
        cardId: widget.cardId,
        name: widget.name,
        description: widget.description,
        characterSetting: widget.characterSetting,
        relationshipBaseline: widget.relationshipBaseline,
        chatStyle: widget.chatStyle,
        currentScene: previous == null ? draft : '',
        previousScene: previous,
        userHint: hint,
        requestId: requestId,
      );
      return (
        ok: result.ok,
        text: result.sceneText,
        errorMessage: result.errorMessage,
        usedModel: result.usedModel,
      );
    }
    final result = await LunaRustBridge.generatePersonaDraft(
      PersonaDraftRequestDto(
        cardId: widget.cardId,
        name: widget.name,
        description: widget.description,
        scene: widget.currentScene,
        relationshipBaseline: widget.relationshipBaseline,
        chatStyle: widget.chatStyle,
        currentPersona: draft,
        previousPersona: previous,
        userHint: hint,
      ),
      requestId: requestId,
    );
    return (
      ok: result.ok,
      text: result.personaText,
      errorMessage: result.errorMessage,
      usedModel: result.usedModel,
    );
  }

  void _apply() {
    final String text = _previewController.text.trim();
    if (text.isEmpty) return;
    HapticFeedback.selectionClick();
    Navigator.of(context).pop(text);
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color mutedInk = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withValues(alpha: 0.68);
    final Color accent = LunaSurface.accentOf(context);
    final Color onAccent = LunaSurface.onAccentOf(context);
    final Color secondaryBtnFill = LunaSurface.fieldFillOf(
      context,
      glassAlpha: 0.12,
    );
    final target = widget.target;
    final hasExisting = _initialDraft.isNotEmpty;

    final Widget body = SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(20.0, 20.0, 20.0, 16.0),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              LunaGlyph.sparkleStar(size: 18.0, color: accent, filled: true),
              const SizedBox(width: 8.0),
              Expanded(
                child: Text(
                  target.buttonLabel,
                  style: TextStyle(
                    color: foreground,
                    fontSize: 17.0,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
            ],
          ),
          if (_isScene) ...[
            const SizedBox(height: 6.0),
            Text(
              _hasResult
                  ? '直接重新生成可换个构思。编辑预览或补充新要求，可接着这一版调整。'
                  : hasExisting
                  ? '将结合「${widget.name}」的人设与当前场景，润色为有弹性作息与生活气息的场景设定。'
                  : '将根据「${widget.name}」的人设，自动构思居住环境、常去地点与弹性作息。',
              style: TextStyle(color: mutedInk, fontSize: 12.8, height: 1.45),
            ),
          ],
          const SizedBox(height: 12.0),
          TextField(
            key: target.controlKey('hint'),
            controller: _hintController,
            readOnly: _generating,
            cursorColor: accent,
            contextMenuBuilder: buildLunaTextMenu,
            minLines: 1,
            maxLines: 3,
            style: TextStyle(color: foreground, fontSize: 14.0),
            decoration: LunaSurface.inputDecoration(
              context,
              glassAlpha: 0.09,
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 13.0,
                vertical: 11.0,
              ),
              hintText: '补充偏好或要求（可选）',
              hintStyle: TextStyle(color: mutedInk, fontSize: 13.2),
            ),
          ),
          LunaGlassReveal(
            child: (_generating || _errorText != null || _hasResult)
                ? Padding(
                    padding: const EdgeInsets.only(top: 14.0),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        if (_generating)
                          Padding(
                            padding: const EdgeInsets.symmetric(vertical: 10.0),
                            child: Text(
                              _isScene ? '正在结合人设构思生活场景…' : '正在构思核心人设…',
                              style: TextStyle(color: mutedInk, fontSize: 13.5),
                            ),
                          ),
                        if (_errorText != null)
                          Padding(
                            padding: const EdgeInsets.only(bottom: 8.0),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: <Widget>[
                                Text(
                                  _errorText!,
                                  style: TextStyle(
                                    color: lunaSettingsErrorColor(context),
                                    fontSize: 13.0,
                                    height: 1.4,
                                  ),
                                ),
                                if (_errorText!.contains('请先配置文本模型')) ...[
                                  const SizedBox(height: 8.0),
                                  prism.PressSurface(
                                    key: target.controlKey('configure_model'),
                                    fill: secondaryBtnFill,
                                    shape: prism.AppShape.full,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 12.0,
                                      vertical: 6.5,
                                    ),
                                    onPressed: () {
                                      HapticFeedback.selectionClick();
                                      final String targetCardId =
                                          widget.cardId ??
                                          LunaRustBridge.activeCharacterCard.id;
                                      final NavigatorState navigator =
                                          Navigator.of(context);
                                      navigator.pop();
                                      navigator.push<void>(
                                        LunaGlassPageRoute<void>(
                                          builder: (_) => TextModelConfigScreen(
                                            cardId: targetCardId,
                                          ),
                                        ),
                                      );
                                    },
                                    child: Text(
                                      '去配置',
                                      style: TextStyle(
                                        color: accent,
                                        fontSize: 12.8,
                                        fontWeight: FontWeight.w600,
                                      ),
                                    ),
                                  ),
                                ],
                              ],
                            ),
                          ),
                        if (_hasResult) ...[
                          Row(
                            children: <Widget>[
                              Text(
                                '生成预览（可自由修改）',
                                style: TextStyle(
                                  color: mutedInk,
                                  fontSize: 12.5,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              if (_usedModel != null) ...[
                                const SizedBox(width: 8),
                                Expanded(
                                  child: Text(
                                    _usedModel!,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    textAlign: TextAlign.end,
                                    style: TextStyle(
                                      color: mutedInk.withValues(alpha: 0.8),
                                      fontSize: 11.5,
                                    ),
                                  ),
                                ),
                              ],
                            ],
                          ),
                          const SizedBox(height: 8.0),
                          TextField(
                            key: target.controlKey('preview'),
                            controller: _previewController,
                            readOnly: _generating,
                            cursorColor: accent,
                            contextMenuBuilder: buildLunaTextMenu,
                            minLines: 4,
                            maxLines: 9,
                            style: TextStyle(
                              color: foreground,
                              fontSize: 13.8,
                              height: 1.5,
                            ),
                            decoration: LunaSurface.inputDecoration(
                              context,
                              glassAlpha: 0.09,
                              contentPadding: const EdgeInsets.all(12.0),
                            ),
                          ),
                        ],
                      ],
                    ),
                  )
                : null,
          ),
          const SizedBox(height: 14.0),
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8.0,
            runSpacing: 8.0,
            children: <Widget>[
              prism.PressSurface(
                fill: const Color(0x00000000),
                shape: prism.AppShape.full,
                inkColor: foreground,
                padding: const EdgeInsets.symmetric(
                  horizontal: 14.0,
                  vertical: 9.0,
                ),
                onPressed: () {
                  HapticFeedback.selectionClick();
                  Navigator.of(context).pop();
                },
                child: Text(
                  '取消',
                  style: TextStyle(
                    color: mutedInk,
                    fontSize: 13.8,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              ListenableBuilder(
                listenable: _edits,
                builder: (_, _) => prism.PressSurface(
                  key: target.controlKey('generate'),
                  fill: secondaryBtnFill,
                  shape: prism.AppShape.full,
                  inert: _generating,
                  showsHover: !_generating,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 15.0,
                    vertical: 9.0,
                  ),
                  onPressed: _generating ? null : _generate,
                  child: Text(
                    _generating
                        ? '生成中…'
                        : !_hasResult
                        ? (hasExisting ? '润色${target.label}' : '开始生成')
                        : _isScene
                        ? '重新生成'
                        : _wantsAlternative
                        ? '换一版'
                        : '继续润色',
                    style: TextStyle(
                      color: _generating ? mutedInk : foreground,
                      fontSize: 13.8,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
              if (_hasResult && !_generating)
                ValueListenableBuilder<TextEditingValue>(
                  valueListenable: _previewController,
                  builder: (BuildContext context, value, _) {
                    final bool canApply = value.text.trim().isNotEmpty;
                    return prism.PressSurface(
                      key: target.controlKey('apply'),
                      fill: canApply ? accent : secondaryBtnFill,
                      shape: prism.AppShape.full,
                      inert: !canApply,
                      showsHover: canApply,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 16.0,
                        vertical: 9.0,
                      ),
                      onPressed: canApply ? _apply : null,
                      child: Text(
                        _isScene ? '应用到场景' : '填入核心人设',
                        style: TextStyle(
                          color: canApply ? onAccent : mutedInk,
                          fontSize: 13.8,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    );
                  },
                ),
            ],
          ),
        ],
      ),
    );

    return PopScope<String>(
      onPopInvokedWithResult: (didPop, _) {
        if (didPop) {
          _dismissed = true;
          _cancelRequest();
        }
      },
      child: Dialog(
        key: target.controlKey('dialog'),
        backgroundColor: Colors.transparent,
        insetPadding: const EdgeInsets.symmetric(
          horizontal: 18.0,
          vertical: 16.0,
        ),
        constraints: const BoxConstraints(maxWidth: 460.0),
        child: LunaSurface.floatingPanel(
          context,
          glassRadius: 28.0,
          frostStrength: 0.36,
          rimIntensity: 0.72,
          child: body,
        ),
      ),
    );
  }
}
