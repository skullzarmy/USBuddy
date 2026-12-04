"""USBuddy Local AI companion integration for Home Assistant (Experimental).

Provides two actions built-in HA integrations do not offer natively:
1. `usbuddy.decide`: Calls USBuddy's `/api/systemone` endpoint (Laya or
   Liquid d1-omni-600M), optionally attaching a live HA camera snapshot,
   returning calibrated Choice/Score/Noul probabilities for automations.
2. `usbuddy.sync_keywords`: Harvests Home Assistant area + entity names and
   pushes them to USBuddy's Whistle STT keyword-biasing list (`PUT /api/voice/status`).
"""

from __future__ import annotations

import base64
from typing import Any

import aiohttp
import voluptuous as vol
from homeassistant.components import camera
from homeassistant.config_entries import ConfigEntry
from homeassistant.core import HomeAssistant, ServiceCall, ServiceResponse, SupportsResponse
from homeassistant.exceptions import HomeAssistantError
from homeassistant.helpers import area_registry as ar
from homeassistant.helpers.aiohttp_client import async_get_clientsession

from .const import CONF_URL, DOMAIN, SERVICE_DECIDE, SERVICE_SYNC_KEYWORDS

DECIDE_SCHEMA = vol.Schema(
    {
        vol.Required("state"): str,
        vol.Required("questions"): list,
        vol.Optional("camera_entity"): str,
        vol.Optional("model"): str,
    }
)

SYNC_KEYWORDS_SCHEMA = vol.Schema(
    {
        vol.Optional("extra_keywords", default=[]): [str],
    }
)


async def async_setup_entry(hass: HomeAssistant, entry: ConfigEntry) -> bool:
    """Set up USBuddy Local AI from a config entry."""
    url: str = entry.data[CONF_URL].rstrip("/")
    hass.data.setdefault(DOMAIN, {})[entry.entry_id] = url
    session = async_get_clientsession(hass)

    async def handle_decide(call: ServiceCall) -> ServiceResponse:
        payload: dict[str, Any] = {
            "state": call.data["state"],
            "questions": call.data["questions"],
        }
        if model := call.data.get("model"):
            payload["model"] = model

        if cam_id := call.data.get("camera_entity"):
            img = await camera.async_get_image(hass, cam_id)
            encoded = base64.b64encode(img.content).decode("ascii")
            mime = img.content_type or "image/jpeg"
            payload["images"] = [f"data:{mime};base64,{encoded}"]

        try:
            async with session.post(
                f"{url}/api/systemone",
                json=payload,
                timeout=aiohttp.ClientTimeout(total=30),
            ) as resp:
                if resp.status >= 400:
                    text = await resp.text()
                    raise HomeAssistantError(
                        f"USBuddy /api/systemone error ({resp.status}): {text}"
                    )
                return await resp.json()
        except aiohttp.ClientError as err:
            raise HomeAssistantError(f"Could not reach USBuddy at {url}: {err}") from err

    async def handle_sync_keywords(call: ServiceCall) -> ServiceResponse:
        names: set[str] = set()
        area_reg = ar.async_get(hass)
        for area in area_reg.async_list_areas():
            if area.name:
                names.add(area.name.strip())
        for state in hass.states.async_all():
            domain = state.domain
            if domain in (
                "light",
                "switch",
                "fan",
                "climate",
                "cover",
                "lock",
                "media_player",
                "scene",
                "script",
                "vacuum",
            ):
                friendly = state.attributes.get("friendly_name")
                if isinstance(friendly, str) and friendly.strip():
                    names.add(friendly.strip())
        for extra in call.data.get("extra_keywords", []):
            if isinstance(extra, str) and extra.strip():
                names.add(extra.strip())

        keywords = sorted(names)[:256]
        try:
            async with session.put(
                f"{url}/api/voice/status",
                json={"whistle_keywords": keywords},
                timeout=aiohttp.ClientTimeout(total=10),
            ) as resp:
                if resp.status >= 400:
                    text = await resp.text()
                    raise HomeAssistantError(
                        f"USBuddy /api/voice/status error ({resp.status}): {text}"
                    )
                return {"synced_count": len(keywords), "keywords": keywords}
        except aiohttp.ClientError as err:
            raise HomeAssistantError(f"Could not reach USBuddy at {url}: {err}") from err

    if not hass.services.has_service(DOMAIN, SERVICE_DECIDE):
        hass.services.async_register(
            DOMAIN,
            SERVICE_DECIDE,
            handle_decide,
            schema=DECIDE_SCHEMA,
            supports_response=SupportsResponse.ONLY,
        )
    if not hass.services.has_service(DOMAIN, SERVICE_SYNC_KEYWORDS):
        hass.services.async_register(
            DOMAIN,
            SERVICE_SYNC_KEYWORDS,
            handle_sync_keywords,
            schema=SYNC_KEYWORDS_SCHEMA,
            supports_response=SupportsResponse.OPTIONAL,
        )
    return True


async def async_unload_entry(hass: HomeAssistant, entry: ConfigEntry) -> bool:
    """Unload a USBuddy config entry."""
    entries = hass.data.get(DOMAIN, {})
    entries.pop(entry.entry_id, None)
    if not entries:
        hass.services.async_remove(DOMAIN, SERVICE_DECIDE)
        hass.services.async_remove(DOMAIN, SERVICE_SYNC_KEYWORDS)
    return True
