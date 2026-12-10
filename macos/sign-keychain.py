#!/usr/bin/env python3
"""Send signing keychain commands to security over stdin."""
import os
import subprocess
import sys


def command(action, keychain, environment):
    password = environment["MEQ_TEMP_KEYCHAIN_PASSWORD"]
    return {
        "create": ["create-keychain", "-p", password, keychain],
        "unlock": ["unlock-keychain", "-p", password, keychain],
        "import": ["import", environment["MEQ_SIGNING_P12"], "-t", "cert", "-f", "pkcs12",
                   "-k", keychain, "-P", environment["MEQ_SIGNING_PASSWORD"], "-T", "/usr/bin/codesign"],
        "authorize": ["set-key-partition-list", "-S", "apple-tool:,apple:,codesign:", "-s",
                      "-k", password, keychain],
    }[action]


def encode(arguments):
    # security's interactive parser accepts quoted strings with backslash escapes.
    if any(any(c in argument for c in "\r\n\0") for argument in arguments):
        raise ValueError("unsupported keychain argument")
    line = " ".join('"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'
                    for value in arguments) + "\n"
    if len(line.encode()) >= 4096:
        raise ValueError("keychain command is too long")
    return line


def main():
    try:
        line = encode(command(sys.argv[1], sys.argv[2], os.environ))
        environment = {key: value for key, value in os.environ.items()
                       if key not in {"MEQ_TEMP_KEYCHAIN_PASSWORD", "MEQ_SIGNING_PASSWORD"}}
        result = subprocess.run(["/usr/bin/security", "-i"], input=line.encode(),
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=environment)
        if result.returncode:
            raise ValueError("keychain command failed")
    except (KeyError, ValueError, IndexError, OSError):
        sys.exit("Could not prepare the temporary signing keychain.")


if __name__ == "__main__":
    main()
