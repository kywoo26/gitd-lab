"""Attribute Windows 4688 process creation events to benchmark requests."""
from collections import Counter
import math


class WindowsAudit:
    def __init__(self, events):
        self.events = events
        self.creations = {}
        self.ancestors = []
        # An event index identifies a creation even if its PID is later reused.
        for index, event in enumerate(events):
            parent = self.creations.get(event["parent"], [])
            self.ancestors.append((parent[-1], *self.ancestors[parent[-1]]) if parent else ())
            self.creations.setdefault(event["pid"], []).append(index)

    def root(self, pid, start, end, image):
        for index in reversed(self.creations.get(pid, [])):
            event = self.events[index]
            if event["time"] <= end:
                if event["time"] >= start and event["image"] == image:
                    return index
                return None
        return None

    def window(self, roots, start, end, *, include_roots=False):
        return Counter(event["image"] for index, event in enumerate(self.events)
                       if start <= event["time"] <= end
                       and ((include_roots and index in roots) or roots.intersection(self.ancestors[index])))

    def descendant_roots(self, index, image):
        return {child for child, event in enumerate(self.events)
                if event["image"] == image and index in self.ancestors[child]}

    def sample_root(self, sample, image):
        start, end = sample_window(sample)
        return self.root(sample["pid"], start, end, image)

    def harness(self, baselines):
        roots = [self.sample_root(sample, "git") for sample in baselines]
        if not roots or any(root is None or not self.ancestors[root] for root in roots):
            return None
        parent = self.ancestors[roots[0]][0]
        if self.events[parent]["image"] == "gitd-bench" and all(self.ancestors[root][0] == parent for root in roots):
            return parent
        return None


def sample_window(sample):
    start = sample["started_ms"]
    return start, start + math.ceil(sample["seconds"] * 1000)
