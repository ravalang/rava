"""Logical record, source work and transient-buffer limits for host capture."""
from __future__ import annotations
from dataclasses import dataclass
from contextlib import contextmanager


class CaptureError(ValueError):
    pass


@dataclass
class Limits:
    metadata: int = 64 * 1024 * 1024
    records: int = 65_536
    hash_work: int = 16 * 1024 * 1024 * 1024
    namespace_work: int = 64 * 1024 * 1024
    evidence: int = 16 * 1024 * 1024


class Budget:
    def __init__(self, limits=None):
        self.limits = limits or Limits()
        self.retained = self.peak = self.records = self.hashed = self.compared = 0
        self.record_peak = 0

    def reserve(self, amount):
        if amount < 0 or self.retained + amount > self.limits.metadata:
            raise CaptureError("native capture metadata limit exceeded")
        self.retained += amount
        self.peak = max(self.peak, self.retained)

    def release(self, amount):
        assert 0 <= amount <= self.retained
        self.retained -= amount

    def record(self, amount):
        if self.records >= self.limits.records:
            raise CaptureError("native capture record limit exceeded")
        self.reserve(amount)
        self.records += 1
        self.record_peak = max(self.record_peak, self.records)

    def release_records(self, amount):
        assert 0 <= amount <= self.records
        self.records -= amount

    def hash(self, amount):
        if self.hashed + amount > self.limits.hash_work:
            raise CaptureError("native capture hash-work limit exceeded")
        self.hashed += amount

    def compare(self, amount):
        if self.compared + amount > self.limits.namespace_work:
            raise CaptureError("native namespace comparison limit exceeded")
        self.compared += amount

    @contextmanager
    def scratch(self, amount):
        self.reserve(amount)
        try:
            yield
        finally:
            self.release(amount)
