import 'dart:convert';
import 'dart:io';

void main() {
  final sourceDir = Platform.script.resolve('./');
  final packagePath = jsonEncode(sourceDir.resolve('build_tool').toFilePath());
  File('pubspec.yaml').writeAsStringSync('''name: build_tool_runner
version: 1.0.0
publish_to: none

environment:
  sdk: '>=3.9.0 <4.0.0'

dependencies:
  build_tool:
    path: $packagePath
''');
  final lock = File.fromUri(sourceDir.resolve('build_tool_runner.lock'));
  File('pubspec.lock').writeAsStringSync(
    lock.readAsStringSync().replaceFirst('"@BUILD_TOOL_PATH@"', packagePath),
  );
}
