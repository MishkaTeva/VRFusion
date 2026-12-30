"""F8 manual same-PC control. Sends only synthetic UDP to the bound local IP."""
import argparse
import ipaddress
import re
import socket
import time

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("local_ip",type=ipaddress.IPv4Address)
    parser.add_argument("port",type=int)
    parser.add_argument("nonce")
    args=parser.parse_args()
    private=tuple(ipaddress.IPv4Network(x) for x in ("10.0.0.0/8","172.16.0.0/12","192.168.0.0/16"))
    if not any(args.local_ip in n for n in private) or not 1024<=args.port<=65535 or not re.fullmatch(r"[a-fA-F0-9]{16}",args.nonce):
        parser.error("specific private local IPv4, unprivileged port and hex nonce required")
    address=str(args.local_ip)
    with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as sock:
        sock.bind((address,0))  # fail unless address belongs to this PC
        for group in range(4):
            tos=184 if group in (1,2) else 0
            try:
                sock.setsockopt(socket.IPPROTO_IP,socket.IP_TOS,tos)
                print("requested",tos,"local readback",sock.getsockopt(socket.IPPROTO_IP,socket.IP_TOS))
            except OSError as exc:
                print("requested",tos,"refused",exc.errno)
            for i in range(100):
                seq=group*100+i
                data=b"F8P1"+args.nonce.encode("ascii")+seq.to_bytes(2,"big")+bytes([tos])+bytes([seq%256])*41
                assert len(data)==64
                sock.sendto(data,(address,args.port))
                time.sleep(.005)
if __name__=="__main__":
    main()
