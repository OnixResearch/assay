{ name = "billing-worker-2", port = 9000, protocol = 'udp, replicas = 3, depends_on = ["api", "db"] }
