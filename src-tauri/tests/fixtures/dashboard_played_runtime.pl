# A stand-in for `hermes dashboard` that answers its readiness probe and
# nothing else (L248).
#
# The app starts it in place of the runtime when `JUNE_HERMES_COMMAND` names a
# script that runs this one. It loads no plugin: it plays a runtime whose code
# plugin never loaded (Hermes logs that and goes on), which answers its probe
# all the same. Every path asked is written to its log (stderr), as
# `played dashboard: GET <path>`, so a test can say what the CLI did with a
# runtime it was handed. It serves no gateway: a run that gets so far fails
# there. Perl, not Python: `/usr/bin/python3` is a shim the run's jail cannot
# start, and no test may borrow an interpreter from the person's own folders.
use strict;
use warnings;
use IO::Socket::INET;

my $port;
for my $i (0 .. $#ARGV - 1) {
    $port = $ARGV[ $i + 1 ] if $ARGV[$i] eq '--port';
}
die "no --port" unless $port;
select(STDERR);
$| = 1;
select(STDOUT);
my $server = IO::Socket::INET->new(
    Listen    => 5,
    LocalAddr => '127.0.0.1',
    LocalPort => $port,
    ReuseAddr => 1,
) or die "bind: $!";
print STDERR "played dashboard: listening $port\n";
while ( my $client = $server->accept ) {
    my $line = <$client> // '';
    my ( undef, $path ) = split ' ', $line;
    $path //= '';
    while ( my $header = <$client> ) { last if $header =~ /^\r?\n$/; }
    print STDERR "played dashboard: GET $path\n";
    my $status = $path eq '/api/status' ? '200 OK' : '404 Not Found';
    print $client "HTTP/1.1 $status\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    close $client;
}
