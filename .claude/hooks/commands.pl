#!/usr/bin/env perl
# Lists the commands that a piece of shell text would run, so that the hooks do
# not mistake a commit message or a heredoc for a command.
#
# Usage: commands.pl <starting folder>, with the shell text on standard input.
# Prints one line for each command, separated by tabs: the folder it runs in,
# its name without a path, and its arguments without quotes. The folder is `?`
# when it cannot be told. A value only known when the command runs, such as a
# variable, appears as the byte 1.
#
# It understands ordinary commands, not every corner of the shell, so the hooks
# catch mistakes but are not a security barrier.
use strict;
use warnings;

my $UNKNOWN  = "\x01";
my $TOPLEVEL = "\x02";    # `$(git rev-parse --show-toplevel)`

our $dir = -d $ARGV[0] ? $ARGV[0] : '?';
our $text = do { local $/; <STDIN> } // '';
our %settings = (HOME => $ENV{HOME}, PWD => $dir eq '?' ? undef : $dir);    # variables whose values are known
$text =~ s/[\x01\x02]//g;
pos($text) = 0;
read_list(0);

# Reads commands until the end, or until the bracket that closes a group.
sub read_list {
    my ($in_group) = @_;
    my (@words, $word, @heredocs);
    my $skip = '';        # what the next word is, if not an argument
    my $end_word = sub {
        return unless defined $word;
        if ($skip eq 'heredoc') { push @heredocs, $word }
        elsif (!$skip) { push @words, $word }
        ($word, $skip) = (undef, '');
    };
    my $end_command = sub { $end_word->(); $skip = ''; run(@words); @words = () };

    while (pos($text) < length $text) {
        if ($text =~ /\G\\\n/gc) { }
        elsif ($text =~ /\G[ \t\r]+/gc) { $end_word->() }
        elsif ($text =~ /\G\n/gc) {
            $end_command->();
            while (defined(my $end = shift @heredocs)) {
                while ($text =~ /\G([^\n]*)(?:\n|\z)/gc) {
                    (my $line = $1) =~ s/^\t+//;
                    last if $line eq $end || pos($text) >= length $text;
                }
            }
        }
        elsif (!defined $word && $text =~ /\G#[^\n]*/gc) { }
        elsif ($text =~ /\G&>>?/gc)  { $end_word->(); $skip = 'file' }
        elsif ($text =~ /\G<<</gc)   { $end_word->(); $skip = 'file' }
        elsif ($text =~ /\G<<-?/gc)  { $end_word->(); $skip = 'heredoc' }
        elsif ($text =~ /\G[<>]\(/gc) { read_group(); $word = ($word // '') . $UNKNOWN }
        elsif ($text =~ /\G[<>]+[&|]?/gc) {
            # In `2>file`, the 2 is not an argument.
            if (defined $word && $word =~ /^\d+$/) { undef $word } else { $end_word->() }
            $skip = 'file';
        }
        elsif ($text =~ /\G[;&|]+/gc) { $end_command->() }
        elsif ($text =~ /\G\(/gc)     { $end_command->(); read_group() }
        elsif ($text =~ /\G\)/gc)     { $end_command->(); return if $in_group }
        elsif ($text =~ /\G'([^']*)'?/gc) { $word = ($word // '') . $1 }
        elsif ($text =~ /\G"/gc)      { $word = ($word // '') . read_quoted() }
        elsif ($text =~ /\G\\(.)/gcs) { $word = ($word // '') . $1 }
        elsif ($text =~ /\G([\$`])/gc) { $word = ($word // '') . read_value($1) }
        elsif ($text =~ /\G([^\s;&|()<>'"\\\$`]+|.)/gcs) { $word = ($word // '') . $1 }
    }
    $end_command->();
}

# A `cd` or a setting inside brackets does not last beyond them.
sub read_group { local $dir = $dir; local %settings = %settings; read_list(1) }

# Reads the rest of a double-quoted string.
sub read_quoted {
    my $value = '';
    while (pos($text) < length $text) {
        if ($text =~ /\G"/gc) { last }
        elsif ($text =~ /\G\\\n/gc) { }
        elsif ($text =~ /\G\\(["\\\$`])/gc) { $value .= $1 }
        elsif ($text =~ /\G([\$`])/gc) { $value .= read_value($1) }
        elsif ($text =~ /\G([^"\\\$`]+|.)/gcs) { $value .= $1 }
    }
    return $value;
}

# Reads what follows a `$` or a backtick.
sub read_value {
    my ($mark) = @_;
    if ($mark eq '`') {
        if ($text =~ /\G([^`]*)`?/gc) { read_text($1) }
        return $UNKNOWN;
    }
    if ($text =~ /\G\(\(/gc) {
        my $depth = 2;
        while ($depth > 0 && $text =~ /\G[^()]*([()])/gc) { $depth += $1 eq '(' ? 1 : -1 }
        return $UNKNOWN;
    }
    if ($text =~ /\G\(\s*git rev-parse --show-toplevel\s*\)/gc) { return $TOPLEVEL }
    if ($text =~ /\G\(/gc) { read_group(); return $UNKNOWN }
    if ($text =~ /\G(?:([A-Za-z_]\w*)|\{([A-Za-z_]\w*)\})/gc) { return $settings{$1 // $2} // $UNKNOWN }
    if ($text =~ /\G\{/gc) {
        my $depth = 1;
        while ($depth > 0 && $text =~ /\G[^{}]*([{}])/gc) { $depth += $1 eq '{' ? 1 : -1 }
        return $UNKNOWN;
    }
    if ($text =~ /\G(?:\w+|[\@*#?!\$-])/gc) { return $UNKNOWN }
    if ($text =~ /\G'((?:[^'\\]|\\.)*)'/gcs) { return $1 }
    return '$';
}

# Reads commands from a string, such as the one given to `bash -c`.
sub read_text {
    local $text = $_[0];
    local $dir = $dir;
    pos($text) = 0;
    read_list(0);
}

sub run {
    my @words = @_;
    # Settings with no command after them, such as `W=/some/folder`, last.
    my @settings = @words && $words[0] eq 'export' ? @words[1 .. $#words] : @words;
    if (!grep { !/^[A-Za-z_]\w*=/ } @settings) {
        for (@settings) { my ($name, $value) = split /=/, $_, 2; $settings{$name} = $value }
        return;
    }
    if (@words && $words[0] =~ /^(?:for|read)$/) { delete $settings{$_} for @words }
    while (@words) {
        # Words and settings that come before a command.
        if ($words[0] =~ /^(?:if|then|elif|else|do|while|until|!|\{)$/ || $words[0] =~ /^[A-Za-z_]\w*\+?=/) {
            shift @words;
            next;
        }
        (my $name = $words[0]) =~ s{.*/}{}s;
        # Commands that run another command.
        if ($name =~ /^(?:env|exec|nohup|nice|caffeinate|timeout|command|builtin|time|sudo)$/) {
            shift @words;
            while (@words && $words[0] =~ /^(?:-.*|\d+(?:\.\d+)?[smhd]?)$/) {
                my $option = shift @words;
                shift @words if $name eq 'env' && $option eq '-u' || $name eq 'timeout' && $option =~ /^-[sk]$/;
            }
            next;
        }
        if ($name =~ /^(?:bash|sh|zsh)$/) {
            shift @words;
            while (@words && $words[0] =~ /^-/) {
                my $option = shift @words;
                return if $option eq '-n';    # only checks the syntax
                shift @words if $option =~ /^-\w*o$/;
                if ($option =~ /^-\w*c$/) { read_text($words[0]) if @words; return }
            }
            next;
        }
        if ($name eq 'eval') { shift @words; read_text(join ' ', @words); return }
        if ($name =~ /^(?:cd|pushd)$/) { shift @words; change_folder(@words); return }
        $words[0] = $name;
        last;
    }
    return unless @words;
    # `gh` accepts this option anywhere, so the hooks need not look for it.
    if ($words[0] eq 'gh') {
        for (my $i = 1; $i < @words;) {
            if ($words[$i] =~ /^(?:-R|--repo)$/) { splice @words, $i, 2 }
            elsif ($words[$i] =~ /^--repo=/) { splice @words, $i, 1 }
            else { $i++ }
        }
    }
    # The hooks split lines at tabs, and would lose an empty argument.
    for (@words) { s/[\t\n]/ /g; $_ = ' ' if $_ eq '' }
    print join("\t", $dir, @words), "\n";
}

sub change_folder {
    my ($target) = grep { !/^-(?:-|[LPe]+)$/ } @_;
    $target //= $ENV{HOME} // $UNKNOWN;
    # Still in the same worktree, which is all that the hooks need to know.
    return if $target =~ /^$TOPLEVEL(?:\/|$)/ && $target !~ /$UNKNOWN|\.\./;
    $target =~ s{^~(?=/|$)}{$ENV{HOME} // $UNKNOWN}e;
    if ($target eq '-' || $target =~ /[$UNKNOWN$TOPLEVEL]/) { $dir = '?'; return }
    if ($target !~ m{^/}) {
        return if $dir eq '?';
        $target = "$dir/$target";
    }
    $dir = -d $target ? $target : '?';
    $settings{PWD} = $dir eq '?' ? undef : $dir;
}
