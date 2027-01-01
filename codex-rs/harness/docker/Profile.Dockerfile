# Use only the verified executor binary as the build context.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
ARG PROFILE
RUN set -eu; \
    case "$PROFILE" in \
        rust) set -- rustc=1.85.1+dfsg1-1+deb13u1 cargo=1.85.1+dfsg1-1+deb13u1 gcc=4:14.2.0-1 libc6-dev ;; \
        python) set -- python3=3.13.5-1 python3-pip=25.1.1+dfsg-1 ;; \
        *) exit 1 ;; \
    esac; \
    apt-get update; \
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "$@"; \
    apt-get clean; \
    rm -rf /var/lib/apt/lists/*; \
    mkdir -p /workspace /input /checks
COPY --chmod=0755 harness-exec /usr/local/bin/harness-exec
WORKDIR /workspace
USER 65534:65534
