#!/usr/bin/env bash
# Checks the built website: every file a page names is there, and opening it loads
# nothing from another site. A link that someone chooses to follow is allowed.
#
# Usage: scripts/check-website.sh [folder], where the folder defaults to
# website/dist/, which `npm run build` makes in website/.
# Exits with 0 if the site passes and 1 if it does not.
set -euo pipefail
site=${1:-"$(cd "$(dirname "$0")/.." && pwd)/website/dist"}
site=${site%/}
page="$site/index.html"
if [ ! -f "$page" ]; then
  echo "there is no index.html in $site"
  exit 1
fi
exec perl - "$site" <<'PERL'
use strict;
use warnings;
use File::Find;
my ($site) = @ARGV;
# The path the site is served under, as in website/astro.config.mjs.
my $BASE = '/echea';
my %problems;
my ($tracks_seen, $clips_seen) = (0, 0);

my @sources;
find({ no_chdir => 1, wanted => sub { push @sources, $_ if /\.(?:html|css|js)$/ && -f } }, $site);

for my $source (@sources) {
    (my $name = $source) =~ s{^\Q$site\E/+}{};
    my $folder = $name =~ m{^(.*)/} ? $1 : '';
    open my $in, '<', $source or die "cannot read $source\n";
    my $text = do { local $/; <$in> };
    my @files;

    # Apart from the address of a link someone may follow, a page holds no address
    # of another site anywhere: not in an element, a style or the script.
    (my $loaded = $text) =~ s{(<a\b[^<>]*?\shref\s*=\s*)(?:"[^"]*"|'[^']*')}{$1""}gi;
    # Nor does a command shown to type, as long as it holds only words.
    $loaded =~ s{<code>[^<]*</code>}{}gi if $name =~ /\.html$/;
    while ($loaded =~ m{((?:\b(?:https?|wss?|ftp):|(?<=["'`(=]))//[\w-][^\s"'`)<>]*|(?<=[0-9][wx], )//[\w-][^\s"'`)<>]*)}gi) {
        $problems{"$name loads from another site: $1"} = 1;
    }

    my $named = sub {
        my ($url) = @_;
        push @files, $url unless $url =~ m{^(?:#|data:|mailto:|//|[a-z][a-z0-9+.-]*:)}i || $url =~ /\$\{/;
    };

    # What elements name. A script is left out, as its `<` is not always a tag.
    if ($name =~ /\.html$/) {
        (my $markup = $text) =~ s{(<script\b[^>]*>).*?</script>}{$1}gsi;
        while ($markup =~ /<[a-zA-Z][\w-]*((?:"[^"]*"|'[^']*'|[^'"<>])*)>/g) {
            my $inside = $1;
            while ($inside =~ /(?<![\w-])(src|srcset|href|poster|data)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))/gi) {
                my ($attribute, $value) = (lc $1, $2 // $3 // $4);
                $named->($_) for $attribute eq 'srcset' ? map { (split ' ')[0] // () } split /,/, $value : $value;
            }
        }
        # The sounds the script fetches are named by the buttons that play them.
        my @tracks = $markup =~ /\sdata-track="([^"]+)"/g;
        my @clips = $markup =~ /\sdata-clip="([^"]+)"/g;
        $tracks_seen ||= @tracks && $name eq 'index.html';
        $clips_seen ||= @clips && $name eq 'features/index.html';
        push @files, map { "$BASE/audio/$_.mp3" } @tracks, @clips;
    }

    # What the styles name.
    $named->($1) while $text =~ /\burl\(\s*["']?([^"')\s]+)/gi;

    for my $file (@files) {
        (my $path = $file) =~ s/[?#].*//s;
        next if $path eq '';
        my @from = split m{/}, $folder;
        if ($path =~ m{^/}) {
            unless ($path =~ s{^\Q$BASE\E(?=/|$)/?}{}) {
                $problems{"$name has a path that is not under $BASE/: $file"} = 1;
                next;
            }
            @from = ();
        }
        my $outside = 0;
        for my $part (split m{/}, $path) {
            if    ($part eq '..')                 { $outside = 1 unless @from; pop @from }
            elsif ($part ne '.' && $part ne '')   { push @from, $part }
        }
        my $target = join '/', $site, @from;
        $target .= '/index.html' if -d $target;
        if    ($outside)    { $problems{"$name has a path that leads outside the site: $file"} = 1 }
        elsif (!-f $target) { $problems{"$name names a missing file: $file"} = 1 }
    }
}

$problems{'index.html has no tracks (data-track)'} = 1 unless $tracks_seen;
$problems{'features/index.html has no effects (data-clip)'} = 1 unless $clips_seen;
print "$_\n" for sort keys %problems;
exit(%problems ? 1 : 0);
PERL
