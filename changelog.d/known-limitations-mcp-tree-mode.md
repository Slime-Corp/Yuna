- Where the kernel refuses unprivileged namespaces (Ubuntu's AppArmor, a container), a seat's
  programs run as a tree of the machine's processes: a seat's init killed at the same moment as
  Yuna leaves its programs running, a setuid program elevates, and a program's `kill -9 -1`
  reaches every process of the user's, the user's session included (ADR-0174).
