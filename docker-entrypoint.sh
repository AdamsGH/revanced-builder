#!/bin/sh
set -e

# Usage modes:
#   <apk_name> <output_name>   — patch mode
#   --list <package>           — list patches for a package
#   --version                  — print embedded tool versions

INPUT_DIR="/input"
OUTPUT_DIR="/output"

if [ "$1" = "--version" ]; then
    echo "cli:     $REVANCED_CLI_JAR"
    echo "patches: $REVANCED_PATCHES_RVP"
    exit 0
fi

if [ "$1" = "--list" ]; then
    PACKAGE="${2:-}"
    if [ -z "$PACKAGE" ]; then
        echo "Usage: --list <package>" >&2
        exit 1
    fi
    exec java -jar "/revanced/$REVANCED_CLI_JAR" \
        list-patches \
        --with-packages \
        --with-descriptions \
        --filter-package-name "$PACKAGE" \
        "/revanced/$REVANCED_PATCHES_RVP"
fi

# Patch mode
APK_NAME="${1:-}"
OUTPUT_NAME="${2:-}"

if [ -z "$APK_NAME" ] || [ -z "$OUTPUT_NAME" ]; then
    echo "Usage: <apk_name> <output_name>" >&2
    exit 1
fi

INPUT_APK="$INPUT_DIR/$APK_NAME"
OUTPUT_APK="$OUTPUT_DIR/$OUTPUT_NAME"

if [ ! -f "$INPUT_APK" ]; then
    echo "Input APK not found: $INPUT_APK" >&2
    exit 1
fi

echo "Patching: $APK_NAME -> $OUTPUT_NAME"
exec java -jar "/revanced/$REVANCED_CLI_JAR" \
    patch \
    --patches "/revanced/$REVANCED_PATCHES_RVP" \
    --out "$OUTPUT_APK" \
    "$INPUT_APK"
