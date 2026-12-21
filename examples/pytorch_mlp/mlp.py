"""2-layer MLP workload (MNIST-style): 784 -> 128 -> 10 with ReLU.

This file is *data* for the leaner example: examples/pytorch_mlp/extract_shapes.py
parses it statically (AST only — it is never executed) and builds a
conservative shape model, which Lean then checks. See
docs/pytorch-mlp-example.md for the full walkthrough.
"""

import torch
import torch.nn as nn


class MLP(nn.Module):
    """Two linear layers with a ReLU in between."""

    def __init__(self):
        super().__init__()
        self.layer1 = nn.Linear(784, 128)
        self.layer2 = nn.Linear(128, 10)

    def forward(self, x):
        x = torch.relu(self.layer1(x))
        return self.layer2(x)


def workload():
    """Example workload: a batch of 32 flattened 28x28 images.

    Expected output shape: [32, 10]. The shape propositions generated from
    this model are universally quantified over the batch dimension B, so
    they cover every batch size, not just 32.
    """
    model = MLP()
    x = torch.randn(32, 784)
    return model(x)
