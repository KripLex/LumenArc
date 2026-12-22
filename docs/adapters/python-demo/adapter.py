"""Read-only simulation. Replace read_status() with a device-specific reader."""
import json
import sys


def read_status():
    return {
        "connected": True,
        "connection": "usb",
        "battery": 94,
        "charging": True,
        "polling_rate": 1000,
    }


if __name__ == "__main__":
    if sys.argv[1:] != ["status"]:
        sys.exit(2)
    print(json.dumps(read_status(), allow_nan=False))
