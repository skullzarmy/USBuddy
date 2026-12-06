---
layout: home
title: USBuddy
titleTemplate: Local AI on a USB stick

hero:
  name: USBuddy
  text: Local AI on a USB stick.
  tagline: Inference engine, model weights, local voice, and chat UI on one exFAT drive. Boot on macOS, Linux, or Windows, then unplug with nothing left behind.
  image:
    src: /icon.png
    alt: USBuddy mascot
  actions:
    - theme: brand
      text: Get Started
      link: /docs/getting-started
    - theme: alt
      text: Model Catalog
      link: /catalog
    - theme: alt
      text: GitHub
      link: https://github.com/skullzarmy/USBuddy
---

<section class="usb-section">
  <h2>Four setups, one layout</h2>
  <p class="usb-section-lead">
    Pick a target below. Every setup runs from the same exFAT drive or local folder.
  </p>
  <StickChooser />
</section>

<section class="usb-section">
  <h2>How it stays safe on any machine</h2>
  <div class="usb-card-grid">
    <div class="usb-card">
      <h3>GGUF RAM gate</h3>
      <p>
        Reads KV-cache geometry straight from the GGUF header before launching <code>llama-server</code> and blocks loads that would push weights into host swap.
      </p>
    </div>
    <div class="usb-card">
      <h3>Zero host footprint</h3>
      <p>
        Binds to <code>127.0.0.1</code>, serves the chat UI from memory, writes nothing to the host during sessions, and exits clean when closed.
      </p>
    </div>
    <div class="usb-card">
      <h3>SHA256 verified</h3>
      <p>
        Checks model weights, projectors, and voice packs on download and launch. Releases ship <code>SHA256SUMS.txt</code>, CycloneDX SBOMs, and SLSA provenance.
      </p>
    </div>
    <div class="usb-card">
      <h3>Speed-tuned transfers</h3>
      <p>
        Probes drive write speed before downloading (1 stream on USB 2.0, up to 4 on NVMe sticks) and aborts cleanly if the drive is pulled.
      </p>
    </div>
    <div class="usb-card">
      <h3>Encrypted vault</h3>
      <p>
        Optional Argon2id + XChaCha20-Poly1305 encryption for saved chats and API tokens on the stick. Keys zeroize on lock or exit.
      </p>
    </div>
    <div class="usb-card">
      <h3>Atomic rollbacks</h3>
      <p>
        Updates stage side-by-side under <code>versions/</code> and flip a single <code>current.json</code> pointer. Roll back in one click.
      </p>
    </div>
  </div>
</section>
