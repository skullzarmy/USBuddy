ARG BUILD_FROM=ubuntu:24.04
FROM ${BUILD_FROM}

ENV DEBIAN_FRONTEND=noninteractive

# Runtime shared libraries required by the binaries living on the mounted
# USBuddy stick:
# - ubuntu:24.04 provides glibc 2.39 (matching the release build toolchain)
# - libgomp1 / libstdc++6 for llama-server, libcactus, piper, and sherpa-onnx
# - libssl3, libxdo3, libgtk-3-0, libayatana-appindicator3-1 for usbuddy-runtime
# - jq to parse Home Assistant's /data/options.json
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates \
      curl \
      jq \
      libayatana-appindicator3-1 \
      libgomp1 \
      libgtk-3-0 \
      libssl3 \
      libstdc++6 \
      libxdo3 \
    && rm -rf /var/lib/apt/lists/*

# Bundle the companion HA custom integration so run.sh can install/update it
# automatically into /homeassistant/custom_components/usbuddy when enabled.
COPY custom_components/usbuddy /opt/usbuddy-integration/usbuddy

COPY config.yaml /opt/usbuddy-addon-config.yaml
COPY run.sh /run.sh
RUN chmod +x /run.sh

CMD ["/run.sh"]
