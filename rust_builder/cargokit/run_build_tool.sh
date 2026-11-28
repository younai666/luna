#!/usr/bin/env bash

set -e

BASEDIR=$(cd -- "$(dirname -- "$0")" && pwd)

mkdir -p "$CARGOKIT_TOOL_TEMP_DIR"

cd "$CARGOKIT_TOOL_TEMP_DIR"

# Write a very simple bin package in temp folder that depends on build_tool package
# from Cargokit. This is done to ensure that we don't pollute Cargokit folder
# with .dart_tool contents.

BUILD_TOOL_PKG_DIR="$BASEDIR/build_tool"

if [[ -z $FLUTTER_ROOT ]]; then # not defined
  DART=dart
else
  DART="$FLUTTER_ROOT/bin/cache/dart-sdk/bin/dart"
fi

LOCK_TEMPLATE="$BASEDIR/build_tool_runner.lock"
LOCK_CACHE=".runner_lock"

mkdir -p "bin"

cat << EOF > "bin/build_tool_runner.dart"
import 'package:build_tool/build_tool.dart' as build_tool;
void main(List<String> args) {
  build_tool.runMain(args);
}
EOF

# Create alias for `shasum` if it does not exist and `sha1sum` exists
if ! [ -x "$(command -v shasum)" ] && [ -x "$(command -v sha1sum)" ]; then
  shopt -s expand_aliases
  alias shasum="sha1sum"
fi

# Dart run will not cache any package that has a path dependency, which
# is the case for our build_tool_runner. So instead we precompile the package
# ourselves.
# To invalidate the cached kernel we use the hash of ls -LR of the build_tool
# package directory. This should be good enough, as the build_tool package
# itself is not meant to have any path dependencies.

if [[ "$OSTYPE" == "darwin"* ]]; then
  PACKAGE_HASH=$(ls -lTR "$BUILD_TOOL_PKG_DIR" | shasum)
else
  PACKAGE_HASH=$(ls -lR --full-time "$BUILD_TOOL_PKG_DIR" | shasum)
fi

PACKAGE_HASH_FILE=".package_hash"

if [ -f "$PACKAGE_HASH_FILE" ]; then
    EXISTING_HASH=$(cat "$PACKAGE_HASH_FILE")
    if [ "$PACKAGE_HASH" != "$EXISTING_HASH" ]; then
        rm "$PACKAGE_HASH_FILE"
    fi
fi

compile_runner() {
  "$DART" "$BASEDIR/prepare_runner.dart"
  "$DART" pub get --enforce-lockfile --no-precompile
  "$DART" compile kernel bin/build_tool_runner.dart
  cp "$LOCK_TEMPLATE" "$LOCK_CACHE"
  echo "$PACKAGE_HASH" > "$PACKAGE_HASH_FILE"
}

if [ ! -f "$PACKAGE_HASH_FILE" ] || [ ! -f "bin/build_tool_runner.dill" ] || ! cmp -s "$LOCK_TEMPLATE" "$LOCK_CACHE"; then
  compile_runner
fi

exit_code=0
"$DART" bin/build_tool_runner.dill "$@" || exit_code=$?
if [ "$exit_code" -eq 253 ]; then
  # Retry once if Dart reports an invalid cached snapshot version.
  compile_runner
  exec "$DART" bin/build_tool_runner.dill "$@"
fi
exit "$exit_code"
