# SPDX-License-Identifier: AGPL-3.0-only
"""生成固定随机种子的模拟向量，只用于回归评测流程。"""
import json
import random


def output(dim):
    rng = random.Random(20261217)
    docs = [[rng.choice([-1, 1]) for _ in range(dim)] for _ in range(200)]
    questions = [
        [v if rng.random() < 0.60 else -v for v in row] for row in docs[:50]
    ]
    return {"docs": docs, "questions": questions}


cases = [
    {"target": i, "words": [100 + i, i] if i % 2 == 0 else [100 + i]}
    for i in range(50)
]
print(json.dumps({"cases": cases, "outputs": [output(64), output(256)]}))
