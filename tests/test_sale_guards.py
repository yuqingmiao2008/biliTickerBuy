from __future__ import annotations

import importlib
import sys
import types


try:
    import qrcode  # noqa: F401
except ModuleNotFoundError:
    sys.modules["qrcode"] = types.ModuleType("qrcode")

buy_helpers = importlib.import_module("task.buy_helpers")


class _Resp:
    def __init__(self, payload):
        self._payload = payload

    def json(self):
        return self._payload


class _Req:
    def __init__(self, payload):
        self._payload = payload

    def get(self, *args, **kwargs):
        return _Resp(self._payload)


def test_sale_lead_seconds_defaults_to_zero(monkeypatch):
    monkeypatch.delenv("BTB_SALE_LEAD_MS", raising=False)
    assert buy_helpers.sale_lead_seconds() == 0.0


def test_sale_lead_seconds_parses_and_clamps(monkeypatch):
    monkeypatch.setenv("BTB_SALE_LEAD_MS", "20")
    assert buy_helpers.sale_lead_seconds() == 0.02
    monkeypatch.setenv("BTB_SALE_LEAD_MS", "9999")
    assert buy_helpers.sale_lead_seconds() == 0.2
    monkeypatch.setenv("BTB_SALE_LEAD_MS", "-20")
    assert buy_helpers.sale_lead_seconds() == -0.02
    monkeypatch.setenv("BTB_SALE_LEAD_MS", "-9999")
    assert buy_helpers.sale_lead_seconds() == -0.2
    monkeypatch.setenv("BTB_SALE_LEAD_MS", "abc")
    assert buy_helpers.sale_lead_seconds() == 0.0


def test_verify_order_ticket_detects_sku_mismatch():
    req = _Req(
        {
            "errno": 0,
            "data": {"sku_id": 999, "screen_id": 222, "pay_money": 6800},
        }
    )
    ok, message = buy_helpers.verify_order_ticket(
        req,
        123,
        {"sku_id": 111, "screen_id": 222, "pay_money": 6800},
    )
    assert ok is False
    assert "sku" in message


def test_verify_order_ticket_detects_money_mismatch():
    req = _Req({"errno": 0, "data": {"pay_money": 13600}})
    ok, message = buy_helpers.verify_order_ticket(
        req,
        123,
        {"sku_id": 111, "screen_id": 222, "pay_money": 6800},
    )
    assert ok is False
    assert "金额" in message


def test_verify_order_ticket_matches_when_fields_present():
    req = _Req(
        {
            "errno": 0,
            "data": {"sku_id": 111, "screen_id": 222, "pay_money": 6800},
        }
    )
    ok, message = buy_helpers.verify_order_ticket(
        req,
        123,
        {"sku_id": 111, "screen_id": 222, "pay_money": 6800},
    )
    assert ok is True
    assert "通过" in message


def test_verify_order_ticket_unknown_fields_does_not_block():
    req = _Req({"errno": 0, "data": {"code_url": "https://example.invalid"}})
    ok, message = buy_helpers.verify_order_ticket(
        req,
        123,
        {"sku_id": 111, "screen_id": 222, "pay_money": 6800},
    )
    assert ok is None
    assert "跳过" in message

def test_wait_until_start_uses_ntp_anchor_not_bili_date(monkeypatch):
    from util.TimeUtil import BiliTimeCheck

    class _Svc:
        time_source = "ntp:test"
        ntp_servers = ("test.example",)
        offset_uncertainty = 0.02

        def get_timeoffset(self):
            return 0.0

        def compute_bili_time_check(self, attempts=2, timeout=1.5):
            return BiliTimeCheck(
                offset_center=0.6,
                delay=0.1,
                date_header="",
                status_code=200,
                source_url="",
            )

        def countdown_now(self):
            return 0.0

        def countdown_time_source(self):
            return "ntp:test"

    class _Perf:
        def __init__(self):
            self.value = -1.0

        def __call__(self):
            self.value += 0.5
            return self.value

    monkeypatch.setattr(buy_helpers, "time_service", _Svc())
    monkeypatch.setattr(buy_helpers.time, "perf_counter", _Perf())
    monkeypatch.setattr(buy_helpers.time, "sleep", lambda _seconds: None)

    messages = [
        event.get("message")
        for event in buy_helpers.wait_until_start("1970-01-01 08:00:04")
        if event.get("message")
    ]
    joined = "\n".join(str(m) for m in messages)
    assert "倒计时锚点" in joined
    assert "Date 时间源" not in joined
    assert "警告：NTP 与会员购 Date" in joined
