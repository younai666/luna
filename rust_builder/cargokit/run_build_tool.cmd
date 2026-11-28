@echo off
setlocal

setlocal ENABLEDELAYEDEXPANSION

SET BASEDIR=%~dp0

if not exist "%CARGOKIT_TOOL_TEMP_DIR%" (
    mkdir "%CARGOKIT_TOOL_TEMP_DIR%" || exit /b 1
)
cd /D "%CARGOKIT_TOOL_TEMP_DIR%" || exit /b 1
if not exist .dart_tool mkdir .dart_tool || exit /b 1

SET BUILD_TOOL_PKG_DIR=%BASEDIR%build_tool
SET DART=%FLUTTER_ROOT%\bin\cache\dart-sdk\bin\dart
SET LOCK_TEMPLATE=%BASEDIR%build_tool_runner.lock
SET LOCK_CACHE=.dart_tool\build_tool_runner.lock

if not exist bin (
    mkdir bin
)

(
    echo import 'package:build_tool/build_tool.dart' as build_tool;
    echo void main^(List^<String^> args^) ^{
    echo    build_tool.runMain^(args^);
    echo ^}
) >bin\build_tool_runner.dart

SET PRECOMPILED=bin\build_tool_runner.dill

REM To detect changes in package we compare output of DIR /s (recursive)
set PREV_PACKAGE_INFO=.dart_tool\package_info.prev
set CUR_PACKAGE_INFO=.dart_tool\package_info.cur

DIR "%BUILD_TOOL_PKG_DIR%" /s > "%CUR_PACKAGE_INFO%_orig"

REM Last line in dir output is free space on harddrive. That is bound to
REM change between invocation so we need to remove it
(
    Set "Line="
    For /F "UseBackQ Delims=" %%A In ("%CUR_PACKAGE_INFO%_orig") Do (
        SetLocal EnableDelayedExpansion
        If Defined Line Echo !Line!
        EndLocal
        Set "Line=%%A")
) >"%CUR_PACKAGE_INFO%"
DEL "%CUR_PACKAGE_INFO%_orig"

REM Compare current directory listing with previous
FC /B "%CUR_PACKAGE_INFO%" "%PREV_PACKAGE_INFO%" > nul 2>&1

If %ERRORLEVEL% neq 0 (
    REM Changed - copy current to previous and remove precompiled kernel
    if exist "%PREV_PACKAGE_INFO%" (
        DEL "%PREV_PACKAGE_INFO%"
    )
    MOVE /Y "%CUR_PACKAGE_INFO%" "%PREV_PACKAGE_INFO%"
    if exist "%PRECOMPILED%" (
        DEL "%PRECOMPILED%"
    )
)

REM There is no CUR_PACKAGE_INFO it was renamed in previous step to %PREV_PACKAGE_INFO%
REM which means  we need to do pub get and precompile
FC /B "%LOCK_TEMPLATE%" "%LOCK_CACHE%" > nul 2>&1
if errorlevel 1 call :compile_runner || exit /b 1
if not exist "%PRECOMPILED%" call :compile_runner || exit /b 1

"%DART%" "%PRECOMPILED%" %*
set "BUILD_TOOL_EXIT_CODE=%ERRORLEVEL%"

REM 253 means invalid snapshot version.
if "%BUILD_TOOL_EXIT_CODE%" neq "253" exit /b %BUILD_TOOL_EXIT_CODE%
call :compile_runner || exit /b 1
"%DART%" "%PRECOMPILED%" %*
exit /b %ERRORLEVEL%

:compile_runner
"%DART%" "%BASEDIR%prepare_runner.dart" || exit /b 1
"%DART%" pub get --enforce-lockfile --no-precompile || exit /b 1
"%DART%" compile kernel bin/build_tool_runner.dart || exit /b 1
copy /Y "%LOCK_TEMPLATE%" "%LOCK_CACHE%" > nul
exit /b %ERRORLEVEL%
