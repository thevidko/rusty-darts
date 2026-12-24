Test fixtures for `darts-update`, made with a real signer (rsign2 0.7.0)
and throwaway, passwordless TEST key pairs whose secret keys were deleted.
Never trust these keys for anything else.

    rsign generate -W -E -p ed25519.pub -s ed25519.key   # Ed25519
    rsign generate -W    -p slh-dsa.pub -s slh-dsa.key   # SLH-DSA (Minisign 2)
    rsign sign -W -s <key> -x <file>.<kind>.minisig \
      -t "rusty-darts 0.2.0 linux-x86_64 rusty-darts-0.2.0-linux-x86_64.tar.gz" \
      rusty-darts-0.2.0-linux-x86_64.tar.gz

The ".tar.gz" is plain text, not an archive; only its signature matters.
