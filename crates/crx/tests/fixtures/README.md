# Test keys

Throwaway keys generated for the `crx` tests with OpenSSL 3. They sign test packages only
and grant nothing.

    openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -outform DER -out rsa-developer.raw
    openssl pkcs8 -topk8 -nocrypt -inform DER -outform DER -in rsa-developer.raw -out rsa-developer.pk8
    openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -outform DER -out rsa-publisher.raw
    openssl pkcs8 -topk8 -nocrypt -inform DER -outform DER -in rsa-publisher.raw -out rsa-publisher.pk8
    openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -outform DER -out ec-p256.raw
    openssl pkcs8 -topk8 -nocrypt -inform DER -outform DER -in ec-p256.raw -out ec-p256.pk8
