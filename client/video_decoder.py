"""Hardware-accelerated H.264 / H.265 (HEVC) video decoder using PyAV (CUDA / D3D11VA / CPU)."""

from __future__ import annotations

from typing import List, Optional, Tuple

from PySide6.QtGui import QImage

from protocol import CODEC_H264, CODEC_H265, CODEC_JPEG

try:
    import av
    from av.codec.hwaccel import HWAccel

    _HAS_AV = True
except Exception:
    av = None  # type: ignore[assignment]
    HWAccel = None  # type: ignore[assignment]
    _HAS_AV = False


def supported_codecs() -> List[str]:
    if _HAS_AV:
        return ["h265", "h264", "jpeg"]
    return ["jpeg"]


class HardwareVideoDecoder:
    """Zero-latency Annex-B H.264 / H.265 decoder with NVIDIA CUDA -> D3D11VA -> CPU fallback."""

    def __init__(self, preferred_backend: str = "auto") -> None:
        self._codec_id: Optional[int] = None
        self._ctx: Optional[object] = None
        self._backend_index: int = 0
        self._preferred_backend: str = preferred_backend
        self.backend_label: str = "JPEG"

    def set_preferred_backend(self, backend: str) -> None:
        norm = (backend or "auto").strip().lower()
        if norm not in ("auto", "cuda", "d3d11va", "cpu"):
            norm = "auto"
        if norm != self._preferred_backend:
            self._preferred_backend = norm
            self.reset()

    def _backend_chain(self) -> List[Tuple[Optional[str], str]]:
        if self._preferred_backend == "cpu":
            return [(None, "CPU")]
        if self._preferred_backend == "cuda":
            return [("cuda", "CUDA"), (None, "CPU")]
        if self._preferred_backend == "d3d11va":
            return [("d3d11va", "D3D11VA"), (None, "CPU")]
        return [("cuda", "CUDA"), ("d3d11va", "D3D11VA"), (None, "CPU")]

    def reset(self) -> None:
        if self._ctx is not None:
            try:
                self._ctx.close()  # type: ignore[attr-defined]
            except Exception:
                pass
        self._ctx = None
        self._codec_id = None
        self._backend_index = 0

    def _codec_name(self, codec_id: int) -> Tuple[str, str]:
        if codec_id == CODEC_H265:
            return "hevc", "H.265"
        return "h264", "H.264"

    def _open_decoder(self, codec_id: int, start_backend: int = 0) -> bool:
        if not _HAS_AV:
            return False
        av_name, display_name = self._codec_name(codec_id)
        backends = self._backend_chain()
        for idx in range(start_backend, len(backends)):
            dev_type, tag = backends[idx]
            try:
                if dev_type is not None:
                    ctx = av.CodecContext.create(
                        av_name, "r", hwaccel=HWAccel(device_type=dev_type)
                    )
                else:
                    ctx = av.CodecContext.create(av_name, "r")
                ctx.flags |= av.codec.context.Flags.low_delay
                # SLICE threading prevents FFmpeg's FRAME threading from buffering 4+ frames!
                ctx.thread_type = "SLICE"
                ctx.thread_count = 4
                ctx.open()
                self._ctx = ctx
                self._codec_id = codec_id
                self._backend_index = idx
                self.backend_label = f"{display_name} ({tag})"
                return True
            except Exception:
                continue
        return False

    @staticmethod
    def _frame_to_qimage(frame: object) -> QImage:
        # Native 32-bit BGRA (Format_RGB32) avoids 24-bit alignment overhead and skips .copy()
        # by keeping the backing numpy array alive on the QImage instance.
        arr = frame.to_ndarray(format="bgra")  # type: ignore[attr-defined]
        h, w, _ = arr.shape
        img = QImage(arr.data, w, h, w * 4, QImage.Format.Format_RGB32)
        img._backing = arr  # type: ignore[attr-defined]
        return img

    def decode(self, codec_id: int, data: bytes) -> Optional[QImage]:
        if codec_id == CODEC_JPEG:
            self.backend_label = "JPEG"
            img = QImage()
            if img.loadFromData(data, "JPG"):
                return img
            return None

        if codec_id not in (CODEC_H264, CODEC_H265) or not _HAS_AV:
            return None

        if self._ctx is None or self._codec_id != codec_id:
            self.reset()
            if not self._open_decoder(codec_id, 0):
                return None

        try:
            packet = av.Packet(data)
            frames = self._ctx.decode(packet)  # type: ignore[attr-defined]
            if not frames:
                return None
            # Render only the latest decoded frame to minimize latency
            return self._frame_to_qimage(frames[-1])
        except Exception:
            # If a hardware decoder fails mid-stream, step down to the next backend
            next_idx = self._backend_index + 1
            self.reset()
            if next_idx <= 2 and self._open_decoder(codec_id, next_idx):
                try:
                    frames = self._ctx.decode(av.Packet(data))  # type: ignore[attr-defined]
                    if frames:
                        return self._frame_to_qimage(frames[-1])
                except Exception:
                    pass
            return None
