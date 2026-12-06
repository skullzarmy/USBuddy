---
layout: home
title: USBuddy
titleTemplate: Local AI on a USB stick

hero:
  name: USBuddy
  text: Local AI on a USB stick.
  tagline: Inference engine, model weights, local voice, and chat UI on one exFAT drive. Boot on macOS, Linux, or Windows, or run from a local folder over LAN.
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
    Every setup runs from the same exFAT drive or local folder.
  </p>
  <StickChooser />
</section>

<section class="usb-section">
  <h2>What is in the box</h2>
  <div class="usb-card-grid">
    <div class="usb-card">
      <h3>Portable exFAT layout</h3>
      <p>
        One drive boots on macOS, Linux, and Windows. Drop any <code>.gguf</code> into <code>models/</code> or Kiwix <code>.zim</code> packs into <code>knowledge/</code>.
      </p>
    </div>
    <div class="usb-card">
      <h3>GGUF RAM check</h3>
      <p>
        Reads KV-cache geometry from each GGUF header before starting <code>llama-server</code>, with <code>F16</code>, <code>Q8_0</code>, and <code>Q4_0</code> context options.
      </p>
    </div>
    <div class="usb-card">
      <h3>SHA256 verification</h3>
      <p>
        Verifies catalog models, projectors, and voice packs on download and launch. Releases include <code>SHA256SUMS.txt</code>, SBOMs, and SLSA provenance.
      </p>
    </div>
    <div class="usb-card">
      <h3>On-drive vault</h3>
      <p>
        Optional Argon2id + XChaCha20-Poly1305 encryption for saved chats and API bridge tokens stored on the drive.
      </p>
    </div>
  </div>
</section>
