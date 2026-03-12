# Stage 1: download revanced-cli and patches
FROM alpine:3.21 AS fetcher

ARG CLI_URL
ARG CLI_NAME
ARG PATCHES_URL
ARG PATCHES_NAME

RUN apk add --no-cache curl ca-certificates

WORKDIR /assets
RUN curl -fL "$CLI_URL" -o "$CLI_NAME"
RUN curl -fL "$PATCHES_URL" -o "$PATCHES_NAME"

# Stage 2: runtime image with JRE only
FROM eclipse-temurin:17-jre-alpine

WORKDIR /revanced

# Copy assets from fetcher stage
COPY --from=fetcher /assets/ ./

# Write versions into image for introspection
ARG CLI_NAME
ARG PATCHES_NAME
ENV REVANCED_CLI_JAR=$CLI_NAME
ENV REVANCED_PATCHES_RVP=$PATCHES_NAME
LABEL revanced.cli.version="$CLI_NAME" \
      revanced.patches.version="$PATCHES_NAME"

# Entrypoint script
COPY docker-entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh

# Volumes expected:
#   /input/<apk>  — source APK (read-only)
#   /output/      — patched APK destination

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
