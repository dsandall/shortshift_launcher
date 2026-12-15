# Open a RapidWright-from-interchange DCP (nextpnr's full placement + routing) and
# report setup/hold slack — the 100%-fidelity STA oracle on nextpnr's own P&R.
# Usage: vivado -mode batch -source report_inter_dcp_sta.tcl -tclargs <dcp> <period_ns> <out_prefix>
if {$argc < 3} { error "need <dcp> <period_ns> <out_prefix>" }
set dcp    [lindex $argv 0]
set period [lindex $argv 1]
set prefix [lindex $argv 2]

open_checkpoint $dcp
report_route_status

# Define the clock at the BUFG output if the checkpoint carries no clock constraint.
if {[llength [get_clocks]] == 0} {
    set bufg_o [get_pins -hier -filter {NAME =~ *BUFG*/O}]
    create_clock -name clk -period $period $bufg_o
}

report_timing_summary -delay_type min_max -file ${prefix}_summary.rpt
set setup_slack [get_property SLACK [get_timing_paths -delay_type max -nworst 1]]
set hold_slack  [get_property SLACK [get_timing_paths -delay_type min -nworst 1]]
set fh [open ${prefix}_slack.json w]
puts $fh "{\"setup_slack_ns\": $setup_slack, \"hold_slack_ns\": $hold_slack, \"clk_period_ns\": $period}"
close $fh
puts "INTER_DCP_STA_RESULT setup_slack_ns=$setup_slack hold_slack_ns=$hold_slack period=$period"
