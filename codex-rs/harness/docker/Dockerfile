# The build context contains only the trusted, stripped Linux executor.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS runtime
RUN --mount=type=bind,source=harness-exec,target=/executor <<'SH'
set -eu
mkdir -p /runtime/bin /runtime/workspace /runtime/input /runtime/checks /runtime/tmp
# Commands used by Docker preflight, workspace setup and the V2 checks.
for tool in sh sleep id grep ls find cat df awk cp chmod touch; do
    cp -L "$(command -v "$tool")" "/runtime/bin/$tool"
done
# Include the architecture-specific loader and transitive shared libraries.
for file in /executor /runtime/bin/*; do
    ldd "$file" >> /dependencies
done
if grep -q 'not found' /dependencies; then
    cat /dependencies >&2
    exit 1
fi
awk '$2 == "=>" && $3 ~ /^\// {print $3} $1 ~ /^\// {print $1}' /dependencies | sort -u > /libraries
while read -r lib; do
    cp -L --parents "$lib" /runtime
done < /libraries
# Debian package notices for the utilities and shared libraries.
cp -L --parents /usr/share/doc/*/copyright /usr/share/common-licenses/* /runtime
SH

FROM scratch
COPY --from=runtime /runtime/ /
COPY --chmod=0755 harness-exec /usr/local/bin/harness-exec
WORKDIR /workspace
USER 65534:65534
