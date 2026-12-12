from __future__ import annotations

import base64
import gc
import json
import time
from types import SimpleNamespace

import httpx
import pytest

from app_cmd.config.BuyConfig import BuyConfig
from cptoken import generate_ctoken
from task import buy as buy_module
from task.buy_helpers import build_base_create_payload, prepare_create_request
from task.buy_types import BuyStreamEvent, BuyStreamState
from util.TimeUtil import DEFAULT_NTP_SERVERS
from util.request.BiliRequest import BiliRequest


def test_default_ntp_servers_are_mainland_china_only():
    forbidden = ("cloudflare", "google", "nist", "apple", "windows", "pool.ntp.org")
    assert len(DEFAULT_NTP_SERVERS) >= 3
    for server in DEFAULT_NTP_SERVERS:
        lower = server.lower()
        for bad in forbidden:
            assert bad not in lower, f"Foreign NTP server not allowed: {server}"
        assert any(dom in lower for dom in (".cn", "aliyun.com", "tencent.com")), (
            f"Expected Mainland China NTP server, got: {server}"
        )


def test_generate_ctoken_byte_layout_and_speed():
    token = generate_ctoken(
        m1=1,
        touchend=2,
        m2=3,
        visibilitychange=4,
        m3=5,
        m4=6,
        beforeunload=7,
        m5=8,
        timer=0x0102,
        timediff=0x0304,
        m6=9,
        m7=10,
        m8=11,
        m9=12,
    )
    raw = base64.b64decode(token)
    assert len(raw) == 32
    assert raw[0] == 1 and raw[1] == 0
    assert raw[2] == 2 and raw[3] == 0
    assert raw[16] == 1 and raw[18] == 2
    assert raw[20] == 3 and raw[22] == 4
    assert raw[30] == 12 and raw[31] == 0

    # Overflow clamps cleanly to 0xFF without raising
    overflow_raw = base64.b64decode(
        generate_ctoken(m1=999, timer=999999, timediff=-5, m9=-1)
    )
    assert overflow_raw[0] == 255
    assert overflow_raw[16] == 255 and overflow_raw[18] == 255
    assert overflow_raw[20] == 255 and overflow_raw[22] == 255
    assert overflow_raw[30] == 255

    t0 = time.perf_counter()
    for _ in range(500):
        generate_ctoken(m1=1, touchend=2, m2=3, timer=10, timediff=1.5)
    elapsed_ms = (time.perf_counter() - t0) * 1000.0
    assert elapsed_ms < 50.0, f"500 ctoken generations took {elapsed_ms:.2f}ms"


def test_buy_stream_state_clone_is_isolated():
    state = BuyStreamState(stage="准备", order_id=123, status="running")
    cloned = state.clone()
    assert cloned == state
    assert cloned is not state
    cloned.stage = "完成"
    assert state.stage == "准备"

    ev = BuyStreamEvent(kind="stage", message="ok", state=state, data={"a": 1})
    ev_clone = ev.clone()
    assert ev_clone == ev
    assert ev_clone.state is not ev.state
    ev_clone.data["a"] = 2
    assert ev.data["a"] == 1


def test_bili_request_caches_cookies_and_skips_double_json_decode(monkeypatch):
    req = BiliRequest(cookies=[{"name": "SESSDATA", "value": "abc"}])

    cookie_reads = {"count": 0}
    orig_get_cookies = req.cookieManager.get_cookies

    def counting_get_cookies(force=False):
        cookie_reads["count"] += 1
        return orig_get_cookies(force=force)

    monkeypatch.setattr(req.cookieManager, "get_cookies", counting_get_cookies)

    json_calls = {"count": 0}

    class _FakeResponse:
        status_code = 200
        content = b'{"errno": 0, "data": {"ok": true}}'

        def raise_for_status(self):
            return None

        def json(self):
            json_calls["count"] += 1
            return {"errno": 0, "data": {"ok": True}}

    class _FakeH2Client:
        def __init__(self):
            self.headers = httpx.Headers()
            self.cookies = httpx.Cookies()

        def post(self, url, json=None, data=None):
            return _FakeResponse()

        def close(self):
            pass

    req._h2_client = _FakeH2Client()

    for _ in range(10):
        resp = req.post(
            "https://show.bilibili.com/api/ticket/order/prepare", data={}, isJson=True
        )
        assert resp.json()["errno"] == 0

    # Cookies synced only ONCE across 10 hot-path requests
    assert cookie_reads["count"] == 1
    # _request() skipped redundant json() parsing because "请先登录" bytes were absent
    assert json_calls["count"] == 10


def test_buy_stream_displays_order_instantly_before_slow_get_pay_param(monkeypatch):
    """End-to-end local overhead from start to ORDER_ID/ORDER_DETAIL_URL must be < 50ms
    even when getPayParam takes 300ms."""

    class _FastFakeRequest:
        def __init__(self, **kwargs):
            self.proxy_manager = SimpleNamespace(proxy_list=["none"])

        def set_100001_handler(self, handler):
            pass

        def get_user_agent(self):
            return "Mozilla/5.0"

        def prewarm_h2_connection(self, url):
            pass

        def current_proxy_status(self):
            return "直连"

        def proxy_pool_status(self):
            return "直连"

        def handle_100001(self, err):
            return False

        def post(self, url, data=None, isJson=False):
            if "prepare" in url:
                return SimpleNamespace(
                    json=lambda: {
                        "errno": 0,
                        "data": {"token": "tok-123", "ptoken": "ptok-123"},
                    }
                )
            if "createV2" in url:
                return SimpleNamespace(
                    json=lambda: {
                        "errno": 0,
                        "data": {"orderId": 987654321},
                    }
                )
            raise AssertionError(f"Unexpected POST url: {url}")

        def get(self, url, data=None, isJson=False):
            if "getPayParam" in url:
                # Simulate slow payment QR API (300ms)
                time.sleep(0.3)
                return SimpleNamespace(
                    json=lambda: {
                        "errno": 0,
                        "data": {"code_url": "weixin://wxpay/test"},
                    }
                )
            raise AssertionError(f"Unexpected GET url: {url}")

    monkeypatch.setattr(buy_module, "BiliRequest", _FastFakeRequest)
    monkeypatch.setattr(
        buy_module,
        "fetch_project_payload",
        lambda request, project_id: {"hotProject": True},
    )
    monkeypatch.setattr(buy_module, "_precheck_notifiers", lambda cfg: None)

    tickets_info = json.dumps(
        {
            "project_id": 12345,
            "screen_id": 67890,
            "sku_id": 11111,
            "count": 1,
            "pay_money": 10000,
            "order_type": 1,
            "detail": "测试漫展",
            "buyer_info": [{"id": 1, "name": "测试"}],
            "deliver_info": {},
            "cookies": [{"name": "SESSDATA", "value": "test"}],
        }
    )
    cfg = BuyConfig(
        tickets_info=tickets_info,
        time_start="",
        show_qrcode=False,
        auto_open_payment_url=False,
    )

    gc_before = gc.isenabled()
    t0 = time.perf_counter()
    order_displayed_ms: float | None = None
    seen_order_id = False
    seen_order_url = False
    seen_pay_code = False

    for event in buy_module.buy_stream(cfg):
        if event.kind == "payment_qr" and event.message:
            if event.message.startswith("ORDER_ID=987654321"):
                seen_order_id = True
                if order_displayed_ms is None:
                    order_displayed_ms = (time.perf_counter() - t0) * 1000.0
            elif event.message.startswith("ORDER_DETAIL_URL="):
                seen_order_url = True
            elif event.message.startswith("PAYMENT_CODE_URL=weixin://wxpay/test"):
                seen_pay_code = True

    assert seen_order_id
    assert seen_order_url
    assert seen_pay_code
    assert order_displayed_ms is not None
    # Order must be displayed BEFORE the 300ms getPayParam call!
    assert order_displayed_ms < 50.0, (
        f"Order display took {order_displayed_ms:.2f}ms (expected < 50ms)"
    )
    # GC must be restored to its original state
    assert gc.isenabled() == gc_before


def test_build_base_create_payload_matches_prepare_create_request():
    tickets_info = {
        "project_id": 1,
        "screen_id": 2,
        "sku_id": 3,
        "count": 1,
        "detail": "drop",
        "sale_start": "drop",
        "username": "drop",
        "_prepare_buyer_info": [],
    }
    base = build_base_create_payload(tickets_info)
    assert "detail" not in base
    assert "sale_start" not in base
    assert "username" not in base
    assert "_prepare_buyer_info" not in base
    assert base["again"] == 1
    assert base["newRisk"] is True
    assert base["requestSource"] == "neul-next"

    class _FakeState:
        created_at_ms = 1000

        def snapshot(self, now_ms=None):
            return SimpleNamespace(
                m1=1,
                touchend=0,
                m2=2,
                visibilitychange=0,
                m3=3,
                m4=4,
                openWindow=1,
                m5=5,
                timer=10,
                timediff=0.0,
                m6=6,
                m7=7,
                m8=8,
                m9=9,
                ticket_collection_t=1000,
                base_timer=10,
            )

    url, payload = prepare_create_request(
        tickets_info,
        "tok",
        is_hot_project=True,
        request_result={"data": {"ptoken": "abc="}},
        ticket_state=_FakeState(),  # type: ignore[arg-type]
        base_payload=base,
        create_url_base="https://show.bilibili.com/api/ticket/order/createV2?project_id=1",
    )
    assert url.endswith("&ptoken=abc")
    assert payload["token"] == "tok"
    assert payload["ptoken"] == "abc"
    assert "token" not in base  # base template not mutated
