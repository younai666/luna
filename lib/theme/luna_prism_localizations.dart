import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:luna/theme/luna_prism.dart' as prism;

/// Chinese localization strings consumed by `prism_ui` popups, sheets, and controls.
class LunaPrismLocalizations extends prism.UiLocalizations {
  LunaPrismLocalizations();

  @override
  String get back => '返回';

  @override
  String get cancel => '取消';

  @override
  String get clearSearch => '清除搜索';

  @override
  String get close => '关闭';

  @override
  String get copy => '复制';

  @override
  String get cut => '剪切';

  @override
  String get dialog => '对话框';

  @override
  String get hidePassword => '隐藏密码';

  @override
  String get more => '更多';

  @override
  String get noSearchResults => '无搜索结果';

  @override
  String get paste => '粘贴';

  @override
  String get reset => '重置';

  @override
  String get search => '搜索';

  @override
  String get select => '选择';

  @override
  String get selectAll => '全选';

  @override
  String get showLess => '收起';

  @override
  String get showMore => '展开';

  @override
  String get showPassword => '显示密码';

  @override
  String get sort => '排序';

  @override
  String get submit => '提交';
}

class LunaPrismLocalizationsDelegate
    extends LocalizationsDelegate<prism.UiLocalizations> {
  const LunaPrismLocalizationsDelegate();

  @override
  bool isSupported(Locale locale) => true;

  static final LunaPrismLocalizations _instance = LunaPrismLocalizations();

  @override
  Future<prism.UiLocalizations> load(Locale locale) =>
      SynchronousFuture<prism.UiLocalizations>(_instance);

  @override
  bool shouldReload(covariant LunaPrismLocalizationsDelegate old) => false;
}

const List<LocalizationsDelegate<dynamic>> lunaLocalizationsDelegates =
    <LocalizationsDelegate<dynamic>>[
      LunaPrismLocalizationsDelegate(),
      ...GlobalMaterialLocalizations.delegates,
    ];
