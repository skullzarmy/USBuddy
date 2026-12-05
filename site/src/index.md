---
layout: home
title: USBuddy
titleTemplate: Portable local AI on a USB stick

hero:
  name: USBuddy
  text: Local AI on a USB stick.
  tagline: Put the inference engine, model weights, voice stack, and chat UI on a single exFAT drive (or run it from a local folder as a LAN AI service). Boot it on Mac, Linux, or Windows, then unplug without leaving a host daemon behind.
  image:
    src: /icon.png
    alt: USBuddy mascot
  actions:
    - theme: brand
      text: Get Started
      link: /docs/getting-started
    - theme: alt
      text: Browse Model Catalog
      link: /catalog
    - theme: alt
      text: GitHub
      link: https://github.com/skullzarmy/USBuddy
---

<section class="usb-section">
  <h2>Choose what you are building</h2>
  <p class="usb-section-lead">
    The graphical installer opens in Guided Mode, walks through required versus optional parts for your hardware, and compares model trade-offs before downloading. Switch to Advanced Mode whenever you want manual control over all 28 LLMs and 13 voice packs.
  </p>
  <StickChooser />
</section>

<section class="usb-section">
  <h2>Engineering guarantees</h2>
  <p class="usb-section-lead">
    Every decision in USBuddy comes from a simple constraint: a portable AI drive has to be safe to run on someone else's machine and safe to yank out when you leave.
  </p>
  <div class="usb-card-grid">
    <div class="usb-card">
      <h3>Anti-swap RAM gate</h3>
      <p>
        Before launching <code>llama-server</code>, USBuddy parses the real KV-cache geometry from each GGUF header and refuses Red-band loads so prompts and weights never spill into host swap.
      </p>
    </div>
    <div class="usb-card">
      <h3>Zero host installation</h3>
      <p>
        <code>usbuddy-runtime</code> binds strictly to <code>127.0.0.1</code>, serves the chat SPA out of RAM, writes nothing during active sessions, and exits cleanly when you close it.
      </p>
    </div>
    <div class="usb-card">
      <h3>Cryptographic verification</h3>
      <p>
        Every catalog model, vision projector, and voice pack is checked against SHA256 on download and launch. Releases publish <code>SHA256SUMS.txt</code>, CycloneDX SBOMs, and SLSA build provenance.
      </p>
    </div>
    <div class="usb-card">
      <h3>Hardware-aware provisioning</h3>
      <p>
        The installer probes sustained write speed on your target drive so slow USB 2.0 sticks stay serial while NVMe thumb drives saturate up to 4 parallel streams, and cancels writes immediately if the drive is pulled.
      </p>
    </div>
    <div class="usb-card">
      <h3>Optional on-drive vault</h3>
      <p>
        Encrypt saved chats and API bridge tokens with Argon2id and XChaCha20-Poly1305 so a misplaced USB stick does not expose your history. Keys are zeroized in RAM on lock or exit.
      </p>
    </div>
    <div class="usb-card">
      <h3>Atomic upgrades and rollback</h3>
      <p>
        New runtime versions stage beside the active tree under <code>versions/</code> and swap via an atomic <code>current.json</code> pointer. If a release misbehaves, roll back in one click.
      </p>
    </div>
  </div>
</section>
