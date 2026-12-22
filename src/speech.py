# Reads {"text", "voices": [[name, share], ...], "speed", "volume"} lines, answers each with {"file"} or {"error"}.
import json, os, sys, wave

out = os.fdopen(os.dup(1), "w", buffering=1)
os.dup2(2, 1)  # Whatever the libraries print must not end up between the answers.
folder, target, threads = sys.argv[1], sys.argv[2], int(sys.argv[3])

import numpy
import onnxruntime
from kokoro_onnx import Kokoro

options = onnxruntime.SessionOptions()
options.intra_op_num_threads = threads
model = os.path.join(folder, "kokoro-v1.0.onnx")
session = onnxruntime.InferenceSession(model, options, providers=["CPUExecutionProvider"])
kokoro = Kokoro.from_session(session, os.path.join(folder, "voices-v1.0.bin"))
# The voice's first letter is its language; the text here is English.
voices = [v for v in kokoro.get_voices() if v[0] in "ab"]
print(json.dumps({"voices": voices}), file=out)

for number, line in enumerate(sys.stdin):
    try:
        job = json.loads(line)
        parts = job["voices"]
        # The accent of the voice with the largest share.
        language = "en-gb" if max(parts, key=lambda p: p[1])[0].startswith("b") else "en-us"
        total = sum(share for _, share in parts)
        blend = sum(kokoro.get_voice_style(name) * (share / total) for name, share in parts)
        audio, rate = kokoro.create(job["text"], voice=blend.astype(numpy.float32), speed=job["speed"], lang=language)
        audio = numpy.clip(audio * job["volume"], -1, 1)
        path = os.path.join(target, f"{number}.wav")
        with wave.open(path, "wb") as file:
            file.setnchannels(1)
            file.setsampwidth(2)
            file.setframerate(rate)
            file.writeframes((audio * 32767).astype("<i2").tobytes())
        print(json.dumps({"file": path}), file=out)
    except Exception as error:
        print(json.dumps({"error": str(error)}), file=out)
